//! Soldes des comptes et prévisionnel de fin de mois.

use crate::base::{est_virement, f, i, p, s, st, type_compte, Ctx};
use crate::credits::{a_venir, correspond_credit, echeances, prevues};
use crate::dates::{ajouter_periode, bornes, cycle, date_iso, iso, jours, mediane};
use crate::mensualites::{liste, references, Op};
use crate::texte::{r2, titre};
use crate::{Erreur, R};
use chrono::NaiveDate;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Solde de chaque compte (`balances`).
pub fn soldes(ctx: &Ctx) -> R<Value> {
    let mut out = Vec::new();
    for a in ctx.lignes("SELECT * FROM accounts ORDER BY id", &[])? {
        let genre = s(&a, "kind").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| type_compte(&st(&a, "name")).into());
        let mut courant = Value::Null;
        if let Some(b) = f(&a, "balance") {
            let depuis: String = s(&a, "balance_at").unwrap_or("").chars().take(10).collect();
            let delta = if depuis.is_empty() {
                0.0
            } else {
                ctx.un("SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE account_id = ? AND date > ?",
                    &[p(i(&a, "id").unwrap()), p(depuis)])?.as_f64().unwrap_or(0.0)
            };
            courant = json!(r2(b + delta - 0.0));
        }
        out.push(json!({"compte": a["name"], "type": genre, "source": a["source"], "solde": courant,
            "solde_releve_le": a["balance_at"], "salaire_a_confirmer": r2(0.0)}));
    }
    let courants: Vec<&Value> = out.iter().filter(|x| x["type"] == "courant" && !x["solde"].is_null()).collect();
    let epargne: Vec<&Value> = out.iter().filter(|x| x["type"] == "epargne" && !x["solde"].is_null()).collect();
    let noms: HashSet<String> = courants.iter().filter_map(|x| x["compte"].as_str().map(String::from)).collect();
    let venir: Vec<Value> = a_venir(ctx)?.into_iter().filter(|c| c["compte"].as_str().map(|n| noms.contains(n)).unwrap_or(false)).collect();
    let total_venir = r2(venir.iter().map(|c| c["montant"].as_f64().unwrap_or(0.0)).sum());
    let solde_courant = if courants.is_empty() { None } else { Some(r2(courants.iter().map(|x| x["solde"].as_f64().unwrap()).sum())) };
    Ok(json!({
        "comptes": out,
        "solde_courant": solde_courant,
        "operations_a_venir": venir.len(),
        "total_operations_a_venir": total_venir,
        "solde_avec_operations_a_venir": solde_courant.map(|x| r2(x + total_venir)),
        "epargne": if epargne.is_empty() { Value::Null } else { json!(r2(epargne.iter().map(|x| x["solde"].as_f64().unwrap()).sum())) },
        "connu": !courants.is_empty(),
        "salaires_a_confirmer": [],
        "total_salaire_a_confirmer": r2(0.0),
    }))
}

/// Échéances des lignes actives de la liste jusqu'à « fin » (`_ref_upcoming`).
fn echeances_liste(items: &[&Value], aujourdhui: NaiveDate, fin: NaiveDate) -> R<Vec<Value>> {
    let mut res = Vec::new();
    for it in items {
        if it["statut"] != "actif" || it["prochain_prevu"].is_null() {
            continue;
        }
        let freq = it["frequence"].as_str().unwrap_or("mensuel");
        let mut d = date_iso(it["prochain_prevu"].as_str().unwrap())?;
        while d <= fin {
            res.push(json!({"nom": it["nom"], "date": iso(d.max(aujourdhui)), "montant": it["montant"], "en_retard": d < aujourdhui,
                "type": it["type"]}));
            d = ajouter_periode(d, freq, 1);
        }
    }
    Ok(res)
}

fn trier_par_date(v: &mut [Value]) {
    v.sort_by(|a, b| a["date"].as_str().unwrap_or("").cmp(b["date"].as_str().unwrap_or("")));
}

/// Solde prévu au soir du jour « fin » (`_project`).
fn projeter(ctx: &Ctx, aujourdhui: NaiveDate, fin: NaiveDate) -> R<Value> {
    let soldes = soldes(ctx)?;
    let liste = liste(ctx, aujourdhui)?;
    let auj = iso(aujourdhui);
    let depenses_liste: Vec<&Value> = liste.iter().filter(|x| x["sens"] == "depense").collect();
    let mut sorties = echeances_liste(&depenses_liste, aujourdhui, fin)?;
    let credits_dus = echeances(ctx, aujourdhui, fin)?;
    let credits_tous = ctx.lignes("SELECT * FROM loans WHERE merchant IS NOT NULL", &[])?;
    let mut prevu = Vec::new();
    for x in prevues(ctx)? {
        if x["statut"] == "prevu" && date_iso(x["date"].as_str().unwrap_or(""))? <= fin {
            prevu.push(x);
        }
    }
    let ponctuel = |x: &Value| {
        let d = x["date"].as_str().unwrap_or("").to_string();
        json!({"nom": x["nom"], "date": if d.as_str() > auj.as_str() { d.clone() } else { auj.clone() }, "montant": x["montant"],
            "en_retard": d.as_str() < auj.as_str(), "type": "ponctuel"})
    };
    sorties.extend(prevu.iter().filter(|x| x["sens"] == "depense").map(ponctuel));
    sorties.extend(credits_dus);
    // Opérations annoncées par la banque (comptes courants) : elles remplacent la prévision équivalente
    let genres: HashMap<String, String> = ctx.lignes("SELECT name, kind FROM accounts", &[])?.iter()
        .map(|r| (st(r, "name"), s(r, "kind").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| type_compte(&st(r, "name")).into())))
        .collect();
    let mut banque = Vec::new();
    for c in a_venir(ctx)? {
        let genre = genres.get(c["compte"].as_str().unwrap_or("")).map(String::as_str).unwrap_or("courant");
        if genre == "courant" && date_iso(c["date"].as_str().unwrap_or(""))? <= fin {
            banque.push(c);
        }
    }
    let refs = references(ctx)?;
    let meme = |pred: &Value, c: &Value| -> bool {
        let dp = date_iso(pred["date"].as_str().unwrap_or("")).ok();
        let dc = date_iso(c["date"].as_str().unwrap_or("")).ok();
        match (dp, dc) {
            (Some(a), Some(b)) if (a - b).num_days().abs() <= 10 => {}
            _ => return false,
        }
        let montant = c["montant"].as_f64().unwrap_or(0.0);
        let (lib, m) = (c["libelle"].as_str().unwrap_or(""), c["marchand"].as_str().unwrap_or(""));
        if refs.iter().any(|x| x.l["name"] == pred["nom"] && x.correspond(lib, m, montant)) {
            return true;
        }
        if credits_tous.iter().any(|l| l["name"] == pred["nom"] && correspond_credit(l, m, lib, montant)) {
            return true;
        }
        pred["type"] == "ponctuel" && (pred["montant"].as_f64().unwrap_or(0.0) - montant.abs()).abs() <= 1.0 && montant < 0.0
    };
    let annonce = |c: &Value, montant: f64| {
        let d = c["date"].as_str().unwrap_or("").to_string();
        json!({"nom": titre(c["marchand"].as_str().unwrap_or("")), "libelle": c["libelle"],
            "date": if d.as_str() > auj.as_str() { d } else { auj.clone() }, "montant": r2(montant), "en_retard": false, "type": "banque"})
    };
    for c in &banque {
        let m = c["montant"].as_f64().unwrap_or(0.0);
        if m < 0.0 {
            sorties.retain(|x| !meme(x, c));
            sorties.push(annonce(c, -m));
        }
    }
    trier_par_date(&mut sorties);
    let rentrees_liste: Vec<&Value> = liste.iter().filter(|x| x["sens"] == "rentree").collect();
    let mut rentrees = echeances_liste(&rentrees_liste, aujourdhui, fin)?;
    rentrees.extend(prevu.iter().filter(|x| x["sens"] == "rentree").map(ponctuel));
    for c in &banque {
        let m = c["montant"].as_f64().unwrap_or(0.0);
        if m > 0.0 {
            rentrees.retain(|x| !meme(x, c));
            rentrees.push(annonce(c, m));
        }
    }
    trier_par_date(&mut rentrees);
    // Dépenses du quotidien : médiane des 3 derniers mois complets (hors liste, crédits et virements internes)
    let genres_id: HashMap<i64, String> = ctx.lignes("SELECT id, name, kind FROM accounts", &[])?.iter()
        .map(|r| (i(r, "id").unwrap(), s(r, "kind").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| type_compte(&st(r, "name")).into())))
        .collect();
    let jc = ctx.jour_cycle;
    let (debut_s, fin_s) = bornes(jc, &cycle(jc, aujourdhui))?;
    let debut_mois = date_iso(&debut_s)?;
    let mut mois = Vec::new();
    let mut m_fin = debut_mois;
    for _ in 0..3 {
        let m_debut = date_iso(&bornes(jc, &cycle(jc, m_fin - jours(1)))?.0)?;
        let lignes = ctx.lignes("SELECT account_id, merchant, label, amount, category FROM transactions WHERE amount < 0 AND date >= ? AND date < ?",
            &[p(iso(m_debut)), p(iso(m_fin))])?;
        if !lignes.is_empty() {
            let mut total = 0.0;
            for r in &lignes {
                let o = Op::de(r);
                let genre = genres_id.get(&i(r, "account_id").unwrap_or(0)).map(String::as_str).unwrap_or("courant");
                if genre == "courant" && !s(r, "category").map(est_virement).unwrap_or(false)
                    && !refs.iter().any(|x| x.correspond_txt(&o.txt, o.montant))
                    && !credits_tous.iter().any(|l| correspond_credit(l, &o.marchand, &o.libelle, o.montant)) {
                    total += -o.montant;
                }
            }
            mois.push(total);
        }
        m_fin = m_debut;
    }
    let habitude = if mois.is_empty() { 0.0 } else { mediane(&mois) };
    let mode = crate::reglages::lire(ctx, "estimation_depenses").unwrap_or_default();
    let budget_q = crate::texte::float_py(&crate::reglages::lire(ctx, "budget_quotidien_mensuel").unwrap_or_default())
        .ok_or_else(|| Erreur::Technique("could not convert string to float".into()))?;
    let mensuel = match mode.as_str() {
        "habitudes" => habitude,
        "budget" => budget_q,
        _ => 0.0,
    };
    let jours_mois = (date_iso(&fin_s)? - debut_mois).num_days() as f64;
    let restants = (fin - aujourdhui).num_days();
    let par_jour = mensuel / jours_mois;
    let variable = r2(par_jour * restants as f64);
    let total_out = r2(sorties.iter().map(|x| x["montant"].as_f64().unwrap_or(0.0)).sum());
    let total_in = r2(rentrees.iter().map(|x| x["montant"].as_f64().unwrap_or(0.0)).sum());
    let actuel = soldes["solde_courant"].as_f64();
    let attente = soldes["total_salaire_a_confirmer"].as_f64().unwrap_or(0.0);
    Ok(json!({
        "aujourd_hui": auj, "fin_du_mois": iso(fin), "jours_restants": restants, "solde_actuel": actuel,
        "prelevements_a_venir": sorties, "total_prelevements_a_venir": total_out,
        "revenus_attendus": rentrees, "total_revenus_attendus": total_in,
        "depense_courante_par_jour": r2(par_jour), "depenses_courantes_mensuelles_habituelles": r2(habitude),
        "mode_estimation": mode, "budget_quotidien_mensuel": budget_q, "depenses_courantes_estimees": variable,
        "solde_prevu_fin_de_mois": actuel.map(|c| r2(c - total_out + total_in - variable)),
        "salaire_attendu": [], "total_salaire_attendu": 0, "salaire_recu_a_confirmer": attente,
        "solde_prevu_avec_salaire": actuel.map(|c| r2(c - total_out + total_in - variable + 0.0 + attente)),
    }))
}

/// Solde prévu à la fin du mois budgétaire, et la veille si le mois va du 25 au 24 (`forecast`).
pub fn previsionnel(ctx: &Ctx) -> R<Value> {
    let auj = ctx.aujourdhui;
    let (debut, fin_s) = bornes(ctx.jour_cycle, &cycle(ctx.jour_cycle, auj))?;
    let mut res = if ctx.jour_cycle > 1 {
        let fin = date_iso(&fin_s)?;
        let mut r = projeter(ctx, auj, fin)?;
        let veille = projeter(ctx, auj, fin - jours(1))?;
        r["veille"] = json!({"date": iso(fin - jours(1)), "solde": veille["solde_prevu_fin_de_mois"]});
        r
    } else {
        let mut r = projeter(ctx, auj, date_iso(&fin_s)? - jours(1))?;
        r["veille"] = Value::Null;
        r
    };
    res["debut_du_mois"] = json!(debut);
    res["jour_debut_mois"] = json!(ctx.jour_cycle);
    Ok(res)
}

/// Solde saisi à la main pour un compte (`set_manual_balance`).
pub fn fixer_solde(ctx: &Ctx, compte: &str, montant: f64) -> R<Value> {
    let id = crate::import::compte(ctx, Some(compte), "manuel")?;
    let genre = ctx.un("SELECT kind FROM accounts WHERE id = ?", &[p(id)])?;
    ctx.exec("UPDATE accounts SET balance = ?, balance_at = ?, kind = COALESCE(kind, ?) WHERE id = ?",
        &[rusqlite::types::Value::Real(montant), p(ctx.iso_maintenant()), p(type_compte(compte)), p(id)])?;
    let g = genre.as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| type_compte(compte).into());
    Ok(json!({"compte": compte, "solde": montant, "type": g}))
}

/// Salaire reçu (il entre dans le solde) ou non (reclassé en « Revenus »).
pub fn confirmer_salaire(ctx: &Ctx, id: i64, recu: bool) -> R<Value> {
    if ctx.un("SELECT id FROM transactions WHERE id = ?", &[p(id)])?.is_null() {
        return Err(Erreur::msg("Opération introuvable"));
    }
    if recu {
        ctx.exec("INSERT OR REPLACE INTO salary_confirmations(tx_id, confirmed_at) VALUES (?, ?)", &[p(id), p(ctx.iso_maintenant())])?;
    } else {
        ctx.exec("UPDATE transactions SET category = 'Revenus', category_manual = 1 WHERE id = ?", &[p(id)])?;
    }
    Ok(json!({"ok": true}))
}
