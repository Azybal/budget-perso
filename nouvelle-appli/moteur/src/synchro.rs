//! Enregistrement d'une synchro bancaire : ce que faisait l'ancien bank_sync.py avec core.py.
//!
//! Le module bancaire caché lit seulement la banque et transmet chaque compte ; le moteur l'enregistre ici
//! (opérations sans doublons, solde, opérations à venir), puis note la synchro dans bank.json.
//! Vérifié par `tests/synchro.rs` contre `references/synchro.py`.

use crate::base::{self, p, p_opt_f, p_opt_s, type_compte};
use crate::import::{ajouter_operations, compte, Brute};
use crate::texte::{arrondi, marchand};
use crate::{Erreur, Moteur, R};
use chrono::{Duration, NaiveDate};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// Site Crédit Agricole de l'appli Mac d'origine (ancien format)
const SITE_CRAGR: &str = "";

/// Un compte tel que la banque l'a renvoyé.
pub struct CompteBanque {
    pub nom: String,
    /// courant / epargne / carte (None : deviné d'après le nom)
    pub genre: Option<String>,
    pub solde: Option<f64>,
    pub operations: Vec<Brute>,
    /// Opérations à venir (None : pas lues, on garde les précédentes). Date absente : aujourd'hui.
    pub a_venir: Option<Vec<(Option<NaiveDate>, String, f64)>>,
}

impl CompteBanque {
    /// Lit un évènement « compte » du module bancaire.
    pub fn depuis_json(v: &Value) -> R<CompteBanque> {
        let date = |x: &Value| x.as_str().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
        let ligne = |x: &Value| -> Option<(Option<NaiveDate>, String, f64)> {
            let a = x.as_array()?;
            Some((date(a.first()?), a.get(1)?.as_str()?.to_string(), a.get(2)?.as_f64()?))
        };
        let nom = v["nom"].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| Erreur::msg("Compte sans nom"))?;
        let operations = v["operations"].as_array().map(|l| l.iter().filter_map(ligne).collect::<Vec<_>>()).unwrap_or_default();
        Ok(CompteBanque {
            nom: nom.to_string(),
            genre: v["type"].as_str().map(String::from),
            solde: v["solde"].as_f64(),
            operations: operations
                .into_iter()
                .filter_map(|(d, libelle, montant)| d.map(|date| Brute { date, libelle, montant }))
                .collect(),
            a_venir: v["a_venir"].as_array().map(|l| l.iter().filter_map(ligne).collect()),
        })
    }
}

impl Moteur {
    fn fichier_etat_banque(&self) -> PathBuf {
        self.chemin_base().parent().map(|d| d.join("bank.json")).unwrap_or_else(|| PathBuf::from("bank.json"))
    }

    /// Contenu de bank.json (vide s'il n'existe pas ou est illisible).
    pub fn etat_banque(&self) -> Map<String, Value> {
        std::fs::read(self.fichier_etat_banque())
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    /// Opérations à garder : depuis 45 jours avant la dernière synchro de cette banque (None : tout l'historique).
    pub fn synchro_depuis(&self, module: &str) -> Option<NaiveDate> {
        let etat = self.etat_banque();
        let ancien_format = !etat.contains_key("par_banque");
        let mut dernier = etat.get("par_banque").and_then(|p| p.get(module)).and_then(|b| b.get("last_sync")).and_then(Value::as_str);
        if dernier.is_none() && module == "cragr" && ancien_format {
            dernier = etat.get("last_sync").and_then(Value::as_str); // synchros d'avant le multi-banques
        }
        let d = dernier.filter(|s| !s.is_empty())?;
        let jour = NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok()?;
        Some(jour - Duration::days(45))
    }

    /// Enregistre un compte lu à la banque. Renvoie le nombre d'opérations ajoutées.
    pub fn synchro_compte(&self, c: &CompteBanque, depuis: Option<NaiveDate>) -> R<i64> {
        let (aujourdhui, maintenant) = self.horloge();
        let ctx = base::ouvrir(self.chemin_base(), aujourdhui, maintenant)?;
        ctx.conn.execute_batch("BEGIN")?;
        let res = (|| -> R<i64> {
            let ops: Vec<Brute> = c
                .operations
                .iter()
                .filter(|o| depuis.is_none_or(|d| o.date >= d))
                .map(|o| Brute { date: o.date, libelle: o.libelle.clone(), montant: o.montant })
                .collect();
            let ajoutees = if ops.is_empty() { 0 } else { ajouter_operations(&ctx, &c.nom, &ops, "banque")?["ajoutees"].as_i64().unwrap_or(0) };
            compte(&ctx, Some(&c.nom), "banque")?;
            let genre = c.genre.clone().unwrap_or_else(|| type_compte(&c.nom).to_string());
            let maintenant = ctx.iso_maintenant();
            ctx.exec("UPDATE accounts SET balance = ?, balance_at = ?, kind = COALESCE(?, kind) WHERE name = ?",
                &[p_opt_f(c.solde), p(maintenant.as_str()), p_opt_s(Some(&genre)), p(c.nom.as_str())])?;
            if genre == "courant" {
                if let Some(a_venir) = &c.a_venir {
                    ctx.exec("DELETE FROM coming WHERE account = ?", &[p(c.nom.as_str())])?;
                    for (d, libelle, montant) in a_venir {
                        let d = d.unwrap_or(ctx.aujourdhui).format("%Y-%m-%d").to_string();
                        ctx.exec("INSERT INTO coming(account, date, label, merchant, amount, fetched_at) VALUES (?,?,?,?,?,?)",
                            &[p(c.nom.as_str()), p(d.as_str()), p(libelle.as_str()), p(marchand(libelle).as_str()), p(arrondi(*montant, 2)), p(maintenant.as_str())])?;
                    }
                }
            }
            Ok(ajoutees)
        })();
        match res {
            Ok(n) => {
                ctx.conn.execute_batch("COMMIT")?;
                Ok(n)
            }
            Err(e) => {
                let _ = ctx.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Note la synchro réussie d'une banque dans bank.json (date, résultat), comme l'ancien bank_sync.py.
    pub fn synchro_terminee(&self, module: &str, nom_banque: &str, nouvelles: i64, comptes: Vec<Value>, site: Option<&str>) -> R<()> {
        let (_, maintenant) = self.horloge();
        let now = maintenant.format("%Y-%m-%dT%H:%M:%S").to_string();
        let mut etat = self.etat_banque();
        let par_banque = etat.entry("par_banque").or_insert_with(|| json!({}));
        if !par_banque.is_object() {
            *par_banque = json!({});
        }
        par_banque[module] = json!({"nom": nom_banque, "last_sync": now, "nouvelles": nouvelles});
        etat.insert("last_sync".into(), json!(now));
        etat.insert("last_result".into(), json!({"nouvelles": nouvelles, "comptes": comptes}));
        if module == "cragr" {
            etat.insert("website".into(), json!(site.filter(|s| !s.is_empty()).unwrap_or(SITE_CRAGR)));
        }
        let mut octets = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut ser = serde_json::Serializer::with_formatter(&mut octets, fmt);
        serde::Serialize::serialize(&Value::Object(etat), &mut ser).map_err(|e| Erreur::Technique(e.to_string()))?;
        ecrire_prive(&self.fichier_etat_banque(), &octets)
    }
}

/// Écrit un fichier lisible seulement par l'utilisateur, en le remplaçant d'un coup.
fn ecrire_prive(chemin: &std::path::Path, octets: &[u8]) -> R<()> {
    let tmp = chemin.with_extension("json.tmp");
    let err = |e: std::io::Error| Erreur::Technique(e.to_string());
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp).map_err(err)?;
        f.write_all(octets).map_err(err)?;
    }
    std::fs::rename(&tmp, chemin).map_err(err)
}
