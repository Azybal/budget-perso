//! Moteur de Budget perso, en Rust.
//!
//! Même base SQLite et mêmes réponses que l'ancien moteur Python : la page envoie une requête
//! (« GET /api/forecast », « POST /api/settings »…), le moteur répond en JSON.
//! Vérifié par le banc d'essai `tests/references.rs`.

pub mod analyses;
pub mod base;
pub mod budget;
pub mod credits;
pub mod dates;
pub mod import;
pub mod mensualites;
pub mod reglages;
pub mod solde;
pub mod synchro;
pub mod texte;
pub mod valeurs;

use analyses::Filtre;
use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use valeurs::{float_de, int_de, str_py, texte, vrai};

/// Erreur renvoyée à la page (statut 400, avec un message en français quand c'est une erreur de saisie).
#[derive(Debug)]
pub enum Erreur {
    Saisie(String),
    Technique(String),
}

impl Erreur {
    pub fn msg(m: impl Into<String>) -> Erreur {
        Erreur::Saisie(m.into())
    }
    pub fn texte(&self) -> &str {
        match self {
            Erreur::Saisie(m) | Erreur::Technique(m) => m,
        }
    }
}

pub type R<T> = Result<T, Erreur>;

/// Le moteur : une base de données, et une date (celle du jour, ou une date figée pour les essais).
pub struct Moteur {
    chemin: PathBuf,
    date_figee: Option<NaiveDate>,
}

impl Moteur {
    pub fn new(chemin: impl AsRef<Path>) -> Moteur {
        Moteur { chemin: chemin.as_ref().to_path_buf(), date_figee: None }
    }

    /// Moteur dont « aujourd'hui » est une date figée (à midi), pour les essais.
    pub fn avec_date(chemin: impl AsRef<Path>, date: NaiveDate) -> Moteur {
        Moteur { chemin: chemin.as_ref().to_path_buf(), date_figee: Some(date) }
    }

    pub fn chemin_base(&self) -> &Path {
        &self.chemin
    }

    fn horloge(&self) -> (NaiveDate, NaiveDateTime) {
        match self.date_figee {
            Some(d) => (d, d.and_time(NaiveTime::from_hms_opt(12, 0, 0).unwrap())),
            None => {
                let n = Local::now().naive_local();
                let n = n.with_nanosecond(0).unwrap_or(n);
                (n.date(), n)
            }
        }
    }

    /// Traite une requête de la page. Renvoie le statut HTTP et la réponse JSON.
    pub fn requete(&self, methode: &str, chemin: &str, corps: &[u8]) -> (u16, Value) {
        let (route, requete) = match chemin.split_once('?') {
            Some((r, q)) => (r, q),
            None => (chemin, ""),
        };
        let Some(route) = route.strip_prefix("/api/") else {
            return (404, json!({"erreur": "introuvable"}));
        };
        // Comme parse_qs : les paramètres vides sont ignorés, on garde la première valeur
        let mut q: HashMap<String, String> = HashMap::new();
        for (k, v) in form_urlencoded::parse(requete.as_bytes()) {
            if !v.is_empty() {
                q.entry(k.into_owned()).or_insert_with(|| v.into_owned());
            }
        }
        let (aujourdhui, maintenant) = self.horloge();
        let mut ctx = match base::ouvrir(&self.chemin, aujourdhui, maintenant) {
            Ok(c) => c,
            Err(e) => return (400, json!({"erreur": e.texte()})),
        };
        let res = if methode == "GET" { lire(&mut ctx, route, &q) } else { ecrire(&mut ctx, route, &q, corps) };
        match res {
            Ok(Some(v)) => (200, v),
            Ok(None) => (404, json!({"erreur": "route inconnue"})),
            Err(e) => (400, json!({"erreur": e.texte()})),
        }
    }
}

fn mois_courant(ctx: &base::Ctx) -> String {
    dates::cycle(ctx.jour_cycle, ctx.aujourdhui)
}

fn lire(ctx: &mut base::Ctx, route: &str, q: &HashMap<String, String>) -> R<Option<Value>> {
    let g = |k: &str| q.get(k).map(String::as_str);
    let entier = |k: &str, defaut: i64| -> R<i64> {
        match g(k) {
            Some(v) => texte::int_py(v).ok_or_else(|| Erreur::Technique(format!("invalid literal for int() with base 10: '{v}'"))),
            None => Ok(defaut),
        }
    };
    let ctx = &*ctx;
    Ok(Some(match route {
        "months" => analyses::mois(ctx)?,
        "summary" => analyses::resume(ctx, g("month"))?,
        "history" => analyses::historique(ctx, entier("months", 12)?)?,
        "transactions" => {
            let (mut debut, mut fin) = (g("start").map(String::from), g("end").map(String::from));
            if let Some(m) = g("month") {
                let (d, f) = dates::bornes(ctx.jour_cycle, m)?;
                debut = Some(d);
                fin = Some(f);
            }
            let genre = g("kind");
            let fl = Filtre {
                debut: debut.as_deref(), fin: fin.as_deref(), categorie: g("category"), recherche: g("search"), compte: g("account"),
                max: (genre == Some("depenses")).then_some(-0.0001), min: (genre == Some("revenus")).then_some(0.0001),
                limite: entier("limit", 5000)?,
            };
            json!(analyses::operations(ctx, &fl)?)
        }
        "balance" => solde::soldes(ctx)?,
        "loans" => {
            let mut v = credits::credits(ctx, ctx.aujourdhui)?;
            v["prelevements_candidats"] = credits::candidats(ctx)?;
            v
        }
        "forecast" => solde::previsionnel(ctx)?,
        "subscriptions" => json!(mensualites::liste(ctx, ctx.aujourdhui)?),
        "settings" => reglages::tous(ctx),
        "about" => reglages::a_propos(ctx)?,
        "coming" => json!(credits::a_venir(ctx)?),
        "debts" => credits::dettes(ctx)?,
        "planned" => json!(credits::prevues(ctx)?),
        "subscription-suggestions" => mensualites::suggestions(ctx)?,
        "budget-category" => {
            let nom = g("name").ok_or_else(|| Erreur::Technique("'name'".into()))?;
            let mois = g("month").map(String::from).unwrap_or_else(|| mois_courant(ctx));
            budget::detail(ctx, nom, &mois, g("q"))?
        }
        "budget-table" => budget::tableau(ctx, &g("month").map(String::from).unwrap_or_else(|| mois_courant(ctx)))?,
        "categories" => analyses::categories(ctx)?,
        "accounts" => analyses::comptes(ctx)?,
        "bank-status" => {
            let etat: Value = ctx.chemin.parent().map(|d| d.join("bank.json"))
                .and_then(|f| std::fs::read(f).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .filter(|v: &Value| v.is_object())
                .unwrap_or_else(|| json!({}));
            json!({"derniere_synchro": etat.get("last_sync"), "resultat": etat.get("last_result")})
        }
        "merchants" => {
            let (d, f) = match g("month") {
                Some(m) => {
                    let (d, f) = dates::bornes(ctx.jour_cycle, m)?;
                    (Some(d), Some(f))
                }
                None => (None, None),
            };
            analyses::marchands(ctx, d.as_deref(), f.as_deref(), 15)?
        }
        _ => return Ok(None),
    }))
}

fn champ<'a>(b: &'a Value, k: &str) -> R<&'a Value> {
    b.get(k).ok_or_else(|| Erreur::Technique(format!("'{k}'")))
}

fn ecrire(ctx: &mut base::Ctx, route: &str, q: &HashMap<String, String>, corps: &[u8]) -> R<Option<Value>> {
    if route == "import" {
        let nom = q.get("filename").map(String::as_str).unwrap_or("");
        let nom = form_urlencoded::parse(format!("x={nom}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
        return Ok(Some(import::importer(ctx, &nom, corps, q.get("account").map(String::as_str))?));
    }
    let b: Value = if corps.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(corps).map_err(|e| Erreur::Technique(e.to_string()))?
    };
    let txt = |v: &Value| texte(v).unwrap_or_default();
    Ok(Some(match route {
        "category" => budget::changer_categorie(ctx, int_de(champ(&b, "id")?)?, champ(&b, "category")?,
            vrai(&b["apply_to_merchant"]), vrai(&b["create_rule"]))?,
        "note" => {
            let id = int_de(champ(&b, "id")?)?;
            let note = b.get("note").cloned().unwrap_or(json!(""));
            ctx.exec("UPDATE transactions SET note = ? WHERE id = ?", &[mensualites::valeur_sql(&note), base::p(id)])?;
            json!({"ok": true})
        }
        "subscription" => mensualites::statut_marchand(ctx, champ(&b, "merchant")?, &b["status"])?,
        "subscription/add" => mensualites::ajouter(ctx, &b)?,
        "subscription/edit" => mensualites::modifier(ctx, &b)?,
        "subscription/state" => mensualites::changer_etat(ctx, &b)?,
        "subscription/delete" => mensualites::supprimer(ctx, int_de(champ(&b, "id")?)?)?,
        "debt/save" => credits::enregistrer_dette(ctx, &b)?,
        "debt/delete" => credits::supprimer(ctx, "debts", int_de(champ(&b, "id")?)?)?,
        "planned/save" => credits::enregistrer_prevue(ctx, &b)?,
        "planned/delete" => credits::supprimer(ctx, "planned", int_de(champ(&b, "id")?)?)?,
        "settings" => {
            let cle = str_py(champ(&b, "key")?);
            reglages::ecrire(ctx, &cle, champ(&b, "value")?)?
        }
        "settings/reset" => reglages::reinitialiser(ctx, &b["keys"])?,
        "export" => reglages::exporter_csv(ctx, champ(&b, "path")?)?,
        "backup" => reglages::sauvegarder(ctx, champ(&b, "path")?)?,
        "loan/save" => credits::enregistrer_credit(ctx, &b)?,
        "loan/hide-candidate" => credits::cacher_candidat(ctx, champ(&b, "merchant")?, b.get("hidden").map(vrai).unwrap_or(true))?,
        "loan/delete" => credits::supprimer(ctx, "loans", int_de(champ(&b, "id")?)?)?,
        "salary/confirm" => solde::confirmer_salaire(ctx, int_de(champ(&b, "id")?)?, b.get("received").map(vrai).unwrap_or(true))?,
        "balance" => solde::fixer_solde(ctx, &txt(champ(&b, "account")?), float_de(champ(&b, "amount")?)?)?,
        "budget" => {
            budget::fixer_budget(ctx, &txt(champ(&b, "category")?), &b["limit"])?;
            json!({"ok": true})
        }
        "budget-category/save" => budget::enregistrer_categorie(ctx, &b["name"], &b["limit"], &b["old_name"])?,
        "budget-category/assign" => budget::ranger(ctx, int_de(champ(&b, "id")?)?, &txt(champ(&b, "category")?), vrai(&b["always"]))?,
        "budget-category/keyword" => budget::ajouter_mot_cle(ctx, &txt(champ(&b, "category")?), &txt(champ(&b, "keyword")?))?,
        "budget-category/keyword-delete" => budget::retirer_mot_cle(ctx, &txt(champ(&b, "category")?), champ(&b, "keyword")?)?,
        "budget-category/delete" => budget::supprimer_categorie(ctx, &txt(champ(&b, "name")?))?,
        "rule" => budget::ajouter_regle(ctx, &txt(champ(&b, "keyword")?), &txt(champ(&b, "category")?))?,
        _ => return Ok(None),
    }))
}

use chrono::Timelike;
