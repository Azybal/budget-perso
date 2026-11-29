//! Mensualités : la liste de référence (abonnements, charges fixes, rentrées régulières) confrontée aux opérations,
//! et repérage des paiements réguliers absents de la liste (simples suggestions).

use crate::base::{est_virement, f, i, p, s, st, Ctx, Ligne};
use crate::dates::{ajouter_periode, date_iso, dernier_jour, iso, jours, mediane};
use crate::texte::{arrondi_entier, kw, r2};
use crate::valeurs::{float_de, int_de, str_py, vide, vrai};
use crate::{Erreur, R};
use chrono::{Datelike, NaiveDate};
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// (nom, période en jours, tolérance, facteur mensuel)
pub const FREQUENCES: &[(&str, f64, f64, f64)] = &[
    ("hebdomadaire", 7.0, 2.0, 52.0 / 12.0),
    ("4 semaines", 28.0, 1.0, 13.0 / 12.0),
    ("mensuel", 30.4, 4.0, 1.0),
    ("trimestriel", 91.0, 8.0, 1.0 / 3.0),
    ("annuel", 365.0, 20.0, 1.0 / 12.0),
];

pub fn facteur(freq: &str) -> Option<f64> {
    FREQUENCES.iter().find(|x| x.0 == freq).map(|x| x.3)
}

fn jours_periode(freq: &str) -> R<i64> {
    Ok(match freq {
        "hebdomadaire" => 7,
        "4 semaines" => 28,
        "mensuel" => 30,
        "trimestriel" => 91,
        "annuel" => 365,
        autre => return Err(Erreur::Technique(format!("'{autre}'"))),
    })
}

/// Opération préparée pour les comparaisons (mots-clés déjà normalisés).
pub struct Op {
    pub date: String,
    pub libelle: String,
    pub marchand: String,
    pub montant: f64,
    pub txt: String,
}

impl Op {
    pub fn de(l: &Ligne) -> Op {
        let libelle = st(l, "label");
        let marchand = st(l, "merchant");
        let txt = format!("{} | {}", kw(&libelle), kw(&marchand));
        Op { date: st(l, "date"), libelle, marchand, montant: f(l, "amount").unwrap_or(0.0), txt }
    }
}

/// Ligne de la liste de référence, préparée.
pub struct Ref {
    pub l: Ligne,
    pub termes: Vec<String>,
    pub signe: i64,
}

impl Ref {
    pub fn de(l: Ligne) -> Ref {
        let termes = kw(s(&l, "keyword").unwrap_or("")).split('+').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        let signe = i(&l, "sign").filter(|x| *x != 0).unwrap_or(-1);
        Ref { l, termes, signe }
    }
    /// L'opération correspond-elle à cette ligne ? (`_sub_matches`)
    pub fn correspond_txt(&self, txt: &str, montant: f64) -> bool {
        if self.termes.is_empty() || (montant < 0.0) != (self.signe < 0) {
            return false;
        }
        if !self.termes.iter().all(|t| txt.contains(t.as_str())) {
            return false;
        }
        let tol = f(&self.l, "tolerance").unwrap_or(0.0);
        let attendu = f(&self.l, "amount").unwrap_or(0.0);
        tol == 0.0 || (montant.abs() - attendu).abs() <= 1f64.max(tol * attendu)
    }
    pub fn correspond(&self, libelle: &str, marchand: &str, montant: f64) -> bool {
        self.correspond_txt(&format!("{} | {}", kw(libelle), kw(marchand)), montant)
    }
}

pub fn references(ctx: &Ctx) -> R<Vec<Ref>> {
    Ok(ctx.lignes("SELECT * FROM manual_subscriptions", &[])?.into_iter().map(Ref::de).collect())
}

/// Prochaine échéance d'une ligne (`_sub_next`).
fn prochaine(l: &Ligne, dernier: Option<NaiveDate>, aujourdhui: NaiveDate) -> R<NaiveDate> {
    let freq = s(l, "frequency").filter(|x| !x.is_empty()).unwrap_or("mensuel");
    let explicite = match s(l, "next_date").filter(|x| !x.is_empty()) {
        Some(d) => Some(date_iso(d)?),
        None => None,
    };
    if let Some(e) = explicite
        && e >= aujourdhui - jours(3) && dernier.map(|d| e > d + jours(5)).unwrap_or(true) {
            return Ok(e);
        }
    let jour = i(l, "payment_day").unwrap_or(0);
    if freq == "hebdomadaire" || freq == "4 semaines" || jour == 0 {
        let base = dernier.or(explicite).unwrap_or(aujourdhui);
        let mut d = if dernier.is_some() { ajouter_periode(base, freq, 1) } else { base };
        while d < aujourdhui - jours(3) {
            d = ajouter_periode(d, freq, 1);
        }
        return Ok(d);
    }
    let dj = dernier_jour(aujourdhui.year(), aujourdhui.month()) as i64;
    let mut cand = NaiveDate::from_ymd_opt(aujourdhui.year(), aujourdhui.month(), jour.min(dj).max(1) as u32).unwrap();
    if freq != "mensuel"
        && let Some(d) = dernier {
            cand = ajouter_periode(d, freq, 1);
            while cand < aujourdhui - jours(7) {
                cand = ajouter_periode(cand, freq, 1);
            }
            return Ok(cand);
        }
    if dernier.map(|d| d >= cand - jours(12)).unwrap_or(false) || cand < aujourdhui - jours(7) {
        cand = ajouter_periode(cand, "mensuel", 1);
    }
    Ok(cand)
}

/// Liste de référence confrontée aux opérations (`subscription_list`).
pub fn liste(ctx: &Ctx, aujourdhui: NaiveDate) -> R<Vec<Value>> {
    let reglage = crate::reglages::lire(ctx, "arret_abonnement_mois").filter(|x| !x.is_empty()).unwrap_or_else(|| "2".into());
    let mois_arret = crate::texte::int_py(&reglage).ok_or_else(|| Erreur::Technique(format!("invalid literal for int(): '{reglage}'")))?;
    let delai_arret = arrondi_entier(30.5 * mois_arret as f64);
    let ops: Vec<Op> = ctx.lignes("SELECT date, label, merchant, amount FROM transactions WHERE date >= ? ORDER BY date",
        &[p(iso(aujourdhui - jours(400)))])?.iter().map(Op::de).collect();
    let mut out: Vec<Value> = Vec::new();
    for l in ctx.lignes("SELECT * FROM manual_subscriptions ORDER BY name", &[])? {
        let r = Ref::de(l);
        let l = &r.l;
        let paiements: Vec<&Op> = ops.iter().filter(|o| r.correspond_txt(&o.txt, o.montant)).collect();
        let dernier = paiements.last();
        let dernier_d = match dernier {
            Some(o) => Some(date_iso(&o.date)?),
            None => None,
        };
        let freq = s(l, "frequency").filter(|x| !x.is_empty()).unwrap_or("mensuel").to_string();
        let mut statut = s(l, "status").filter(|x| !x.is_empty()).unwrap_or("actif").to_string();
        let mut alerte = Value::Null;
        if statut == "resilie" {
            if let (Some(d), Some(c)) = (dernier_d, s(l, "cancelled_on").filter(|x| !x.is_empty()))
                && d > date_iso(c)? {
                    alerte = json!(format!("Encore prélevé le {} après la résiliation", d.format("%d/%m")));
                }
        } else if let Some(d) = dernier_d {
            let limite = if matches!(freq.as_str(), "hebdomadaire" | "4 semaines" | "mensuel") { delai_arret } else { jours_periode(&freq)? + delai_arret };
            if (aujourdhui - d).num_days() > limite {
                statut = "arrete".into();
            }
        }
        let nxt = if statut == "actif" { Some(prochaine(l, dernier_d, aujourdhui)?) } else { None };
        let fac = facteur(&freq).unwrap_or(1.0);
        let montant = f(l, "amount").unwrap_or(0.0);
        let dernier_montant = dernier.map(|o| r2(o.montant.abs()));
        let tol = f(l, "tolerance").unwrap_or(0.0);
        let hausse = match dernier_montant {
            Some(m) if m != 0.0 && tol == 0.0 => json!(r2(m - montant)),
            _ => json!(0),
        };
        out.push(json!({
            "id": l["id"], "marchand": l["name"], "nom": l["name"],
            "type": s(l, "kind").filter(|x| !x.is_empty()).unwrap_or("abonnement"),
            "sens": if r.signe > 0 { "rentree" } else { "depense" },
            "categorie": s(l, "category").filter(|x| !x.is_empty()).unwrap_or("Abonnements & streaming"),
            "frequence": freq, "jour": l["payment_day"], "montant": r2(montant),
            "cout_mensuel": r2(montant * fac), "cout_annuel": r2(montant * fac * 12.0),
            "mot_cle": l["keyword"], "tolerance": l["tolerance"],
            "dernier_paiement": dernier_d.map(iso), "dernier_montant": dernier_montant,
            "paiements_vus": paiements.len(), "prochain_prevu": nxt.map(iso),
            "en_attente": nxt.map(|n| n < aujourdhui).unwrap_or(false),
            "statut": statut, "resilie_le": l["cancelled_on"], "alerte": alerte,
            "note": l["note"], "actif": statut == "actif", "hausse_de_prix": hausse,
        }));
    }
    let ordre = |x: &Value| match x["statut"].as_str() {
        Some("actif") => 0,
        Some("arrete") => 1,
        Some("resilie") => 2,
        _ => 3,
    };
    out.sort_by(|a, b| {
        ordre(a).cmp(&ordre(b))
            .then_with(|| a["type"].as_str().unwrap_or("").cmp(b["type"].as_str().unwrap_or("")))
            .then_with(|| b["cout_mensuel"].as_f64().unwrap().partial_cmp(&a["cout_mensuel"].as_f64().unwrap()).unwrap())
    });
    Ok(out)
}

/// Paiements réguliers repérés dans les opérations (`_detect_recurring`, dépenses seulement).
pub fn reperer(ctx: &Ctx, inclure_ignores: bool, inclure_virements: bool) -> R<Vec<Value>> {
    let statuts: BTreeMap<String, String> = ctx.lignes("SELECT * FROM subscription_overrides", &[])?.iter()
        .map(|r| (st(r, "merchant"), st(r, "status"))).collect();
    let modifs: BTreeMap<String, Ligne> = ctx.lignes("SELECT * FROM subscription_edits", &[])?.into_iter()
        .map(|r| (st(&r, "merchant"), r)).collect();
    let lignes = ctx.lignes("SELECT account_id, merchant, date, amount, category, label FROM transactions WHERE amount < 0 ORDER BY merchant, date", &[])?;
    let mut groupes: Vec<(String, Vec<&Ligne>)> = Vec::new();
    for r in &lignes {
        let m = st(r, "merchant");
        match groupes.last_mut() {
            Some((k, v)) if *k == m => v.push(r),
            _ => {
                if let Some((_, v)) = groupes.iter_mut().find(|(k, _)| *k == m) {
                    v.push(r);
                } else {
                    groupes.push((m, vec![r]));
                }
            }
        }
    }
    let aujourdhui = ctx.aujourdhui;
    let mut out = Vec::new();
    for (marchand, ops) in &groupes {
        let statut = statuts.get(marchand).cloned();
        if statut.as_deref() == Some("ignored") && !inclure_ignores {
            continue;
        }
        if ops.len() < 2 {
            continue;
        }
        let montants: Vec<f64> = ops.iter().map(|t| f(t, "amount").unwrap_or(0.0).abs()).collect();
        let med = mediane(&montants);
        let proches: Vec<&&Ligne> = ops.iter().filter(|t| (f(t, "amount").unwrap_or(0.0).abs() - med).abs() <= 2f64.max(0.15 * med)).collect();
        if proches.len() < 2 {
            continue;
        }
        let confirme = statut.as_deref() == Some("confirmed");
        if !confirme {
            if s(proches.last().unwrap(), "category").map(est_virement).unwrap_or(false) && !inclure_virements {
                continue;
            }
            if (proches.len() as f64) / (ops.len() as f64) < 0.6 {
                continue;
            }
        }
        let dates: Vec<NaiveDate> = proches.iter().map(|t| date_iso(s(t, "date").unwrap_or(""))).collect::<R<_>>()?;
        let ecarts: Vec<f64> = dates.windows(2).map(|w| (w[1] - w[0]).num_days()).filter(|d| *d > 0).map(|d| d as f64).collect();
        if ecarts.is_empty() {
            continue;
        }
        let g = mediane(&ecarts);
        let mut freq: Option<(&str, f64, f64)> = None;
        for (nom, periode, tol, fac) in FREQUENCES {
            if (g - periode).abs() <= *tol {
                let reguliers = ecarts.iter().filter(|x| (*x - periode).abs() <= tol * 1.5).count() as f64 / ecarts.len() as f64;
                if reguliers >= 0.6 {
                    freq = Some((nom, *periode, *fac));
                }
                break;
            }
        }
        if freq.is_none() && !confirme {
            continue;
        }
        let mut freq = freq.unwrap_or(("mensuel", 30.4, 1.0));
        if (freq.0 == "mensuel" || freq.0 == "hebdomadaire") && proches.len() < 3 && !confirme {
            continue;
        }
        let modif = modifs.get(marchand);
        if let Some(fr) = modif.and_then(|m| s(m, "frequency")).and_then(|x| FREQUENCES.iter().find(|f| f.0 == x)) {
            freq = (fr.0, fr.1, fr.3);
        }
        let dernier = *dates.last().unwrap();
        let mut nxt = ajouter_periode(dernier, freq.0, 1);
        let mut actif = ((aujourdhui - dernier).num_days() as f64) <= freq.1 * 1.6;
        let mut montant = f(proches.last().unwrap(), "amount").unwrap_or(0.0).abs();
        let mut modifie = false;
        if let Some(m) = modif
            && iso(dernier).as_str() <= st(m, "edited_at").get(..10).unwrap_or("") {
                if let Some(a) = f(m, "amount") {
                    montant = a;
                    modifie = true;
                }
                if let Some(nd) = s(m, "next_date").filter(|x| !x.is_empty()) {
                    nxt = date_iso(nd)?;
                    modifie = true;
                    actif = true;
                }
            }
        out.push(json!({
            "id": null, "marchand": marchand, "libelle_exemple": proches.last().unwrap()["label"],
            "categorie": proches.last().unwrap()["category"], "frequence": freq.0,
            "montant": r2(montant), "cout_mensuel": r2(montant * freq.2), "cout_annuel": r2(montant * freq.2 * 12.0),
            "occurrences": proches.len(), "premier_paiement": iso(dates[0]), "dernier_paiement": iso(dernier),
            "prochain_prevu": iso(nxt), "actif": actif,
            "hausse_de_prix": r2(montant - f(proches[0], "amount").unwrap_or(0.0).abs()),
            "statut": statut.unwrap_or_else(|| "detecte".into()), "modifie": modifie,
        }));
    }
    out.sort_by(|a, b| {
        (!a["actif"].as_bool().unwrap()).cmp(&!b["actif"].as_bool().unwrap())
            .then_with(|| b["cout_mensuel"].as_f64().unwrap().partial_cmp(&a["cout_mensuel"].as_f64().unwrap()).unwrap())
    });
    Ok(out)
}

/// Paiements réguliers repérés mais absents de la liste et des crédits.
pub fn suggestions(ctx: &Ctx) -> R<Value> {
    let refs = references(ctx)?;
    let credits = ctx.lignes("SELECT * FROM loans WHERE merchant IS NOT NULL", &[])?;
    let mut res = Vec::new();
    for d in reperer(ctx, false, false)? {
        if !d["actif"].as_bool().unwrap_or(false) {
            continue;
        }
        let lib = d["libelle_exemple"].as_str().unwrap_or("");
        let m = d["marchand"].as_str().unwrap_or("");
        let montant = d["montant"].as_f64().unwrap_or(0.0);
        if refs.iter().any(|x| x.correspond(lib, m, -montant)) {
            continue;
        }
        if credits.iter().any(|l| crate::credits::correspond_credit(l, m, lib, montant)) {
            continue;
        }
        let mut o = serde_json::Map::new();
        for k in ["marchand", "libelle_exemple", "categorie", "frequence", "montant", "dernier_paiement", "occurrences"] {
            o.insert(k.into(), d[k].clone());
        }
        res.push(Value::Object(o));
    }
    Ok(json!(res))
}

pub fn valeur_sql(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(x) => Sql::Text(x.clone()),
        autre => Sql::Text(autre.to_string()),
    }
}

/// Ajoute une ligne à la liste (`add_manual_subscription`).
pub fn ajouter(ctx: &Ctx, b: &Value) -> R<Value> {
    let nom = b["name"].as_str().unwrap_or("").trim().to_string();
    if !vrai(&b["name"]) || nom.is_empty() {
        return Err(Erreur::msg("Le nom est obligatoire."));
    }
    let montant = float_de(&b["amount"])?.abs();
    let frequence = match b.get("frequency") {
        None => "mensuel".to_string(),
        Some(v) => str_py(v),
    };
    if facteur(&frequence).is_none() {
        return Err(Erreur::msg(format!("Fréquence inconnue : {frequence}")));
    }
    let prochaine = b["next_date"].as_str().filter(|x| !x.is_empty()).map(String::from);
    if let Some(d) = &prochaine {
        date_iso(d)?;
    }
    let mut jour = if vide(&b["payment_day"]) { None } else { Some(int_de(&b["payment_day"])?) };
    if jour.is_none() && frequence == "mensuel"
        && let Some(d) = &prochaine {
            jour = Some(date_iso(d)?.day() as i64);
        }
    let genre = b["kind"].as_str().filter(|x| !x.is_empty()).unwrap_or("abonnement").to_string();
    let signe = if b["kind"].as_str() == Some("revenu") { 1 } else { -1 };
    let mot = b["keyword"].as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| nom.clone());
    let id = ctx.insert("INSERT INTO manual_subscriptions(name, amount, frequency, next_date, category, note, payment_day, keyword, \
        tolerance, kind, sign, status, cancelled_on) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)", &[
        p(nom.as_str()), Sql::Real(montant), p(frequence.as_str()), p(prochaine.clone().unwrap_or_default()),
        p(b["category"].as_str().filter(|x| !x.is_empty()).unwrap_or("Abonnements & streaming")), valeur_sql(&b["note"]),
        jour.map(Sql::Integer).unwrap_or(Sql::Null), p(mot.trim()), valeur_sql(&b["tolerance"]), p(genre.as_str()),
        Sql::Integer(signe), p("actif"), Sql::Null])?;
    Ok(json!({"id": id, "nom": nom}))
}

/// Modifie une ligne de la liste (`edit_subscription`).
pub fn modifier(ctx: &Ctx, b: &Value) -> R<Value> {
    if !vrai(&b["id"]) {
        return Err(Erreur::msg("Abonnement non précisé"));
    }
    let id = int_de(&b["id"])?;
    let l = ctx.ligne("SELECT * FROM manual_subscriptions WHERE id = ?", &[p(id)])?.ok_or_else(|| Erreur::msg("Abonnement introuvable"))?;
    let freq_b = b["frequency"].as_str().filter(|x| !x.is_empty());
    if let Some(fr) = freq_b
        && facteur(fr).is_none() {
            return Err(Erreur::msg(format!("Fréquence inconnue : {fr}")));
        }
    let freq = freq_b.map(String::from).unwrap_or_else(|| st(&l, "frequency"));
    let prochaine = b["next_date"].as_str().filter(|x| !x.is_empty());
    let mut jour: Option<i64> = None;
    if let Some(d) = prochaine {
        let nd = date_iso(d)?;
        if freq == "mensuel" {
            jour = Some(nd.day() as i64);
        }
    }
    let texte_ou = |k: &str, defaut: &str| b[k].as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| defaut.to_string());
    let montant = if vide(&b["amount"]) { l["amount"].clone() } else { json!(float_de(&b["amount"])?.abs()) };
    let mot = b["keyword"].as_str().filter(|x| !x.is_empty()).map(String::from)
        .or_else(|| s(&l, "keyword").filter(|x| !x.is_empty()).map(String::from))
        .unwrap_or_else(|| st(&l, "name"));
    ctx.exec("UPDATE manual_subscriptions SET name=?, amount=?, frequency=?, next_date=?, category=?, payment_day=?, \
        keyword=?, kind=?, note=? WHERE id=?", &[
        p(texte_ou("name", &st(&l, "name")).trim()), valeur_sql(&montant), p(freq.as_str()),
        p(texte_ou("next_date", &st(&l, "next_date"))),
        b["category"].as_str().filter(|x| !x.is_empty()).map(p).unwrap_or_else(|| valeur_sql(&l["category"])),
        jour.map(Sql::Integer).unwrap_or_else(|| valeur_sql(&l["payment_day"])),
        p(mot.trim()),
        b["kind"].as_str().filter(|x| !x.is_empty()).map(p).unwrap_or_else(|| valeur_sql(&l["kind"])),
        if b["note"].is_null() { valeur_sql(&l["note"]) } else { valeur_sql(&b["note"]) },
        p(id)])?;
    Ok(json!({"ok": true}))
}

pub fn changer_etat(ctx: &Ctx, b: &Value) -> R<Value> {
    let statut = str_py(b.get("status").ok_or_else(|| Erreur::Technique("'status'".into()))?);
    let id = int_de(b.get("id").ok_or_else(|| Erreur::Technique("'id'".into()))?)?;
    if statut != "actif" && statut != "resilie" {
        return Err(Erreur::msg("Statut inconnu"));
    }
    let le = if statut == "resilie" {
        p(b["date"].as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| iso(ctx.aujourdhui)))
    } else {
        Sql::Null
    };
    ctx.exec("UPDATE manual_subscriptions SET status = ?, cancelled_on = ? WHERE id = ?", &[p(statut.as_str()), le, p(id)])?;
    Ok(json!({"ok": true}))
}

pub fn supprimer(ctx: &Ctx, id: i64) -> R<Value> {
    let n = ctx.exec("DELETE FROM manual_subscriptions WHERE id = ?", &[p(id)])?;
    Ok(json!({"supprimes": n}))
}

/// Marque un paiement repéré comme ignoré / confirmé (`set_subscription_status`).
pub fn statut_marchand(ctx: &Ctx, marchand: &Value, statut: &Value) -> R<Value> {
    let st_ = statut.as_str().unwrap_or("");
    if statut.is_null() || st_.is_empty() || st_ == "detecte" {
        ctx.exec("DELETE FROM subscription_overrides WHERE merchant = ?", &[valeur_sql(marchand)])?;
    } else {
        ctx.exec("INSERT OR REPLACE INTO subscription_overrides(merchant, status) VALUES (?, ?)", &[valeur_sql(marchand), valeur_sql(statut)])?;
    }
    Ok(json!({"ok": true}))
}
