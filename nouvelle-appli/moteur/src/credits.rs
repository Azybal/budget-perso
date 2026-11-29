//! Crédits, argent qu'on me doit, dépenses ponctuelles prévues, opérations à venir annoncées par la banque.

use crate::base::{f, i, p, p_opt_f, p_opt_i, s, st, Ctx, Ligne};
use crate::dates::{ajouter_periode, date_iso, iso, jours, prochaine_echeance};
use crate::mensualites::{references, reperer, valeur_sql, Op};
use crate::texte::{kw, r1, r2, sans_accents};
use crate::valeurs::{float_de, int_de, vide, vrai};
use crate::{Erreur, R};
use chrono::NaiveDate;
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};
use std::collections::HashSet;

const MOTS_CREDIT: &[&str] = &["PRET", "CREDIT", "FINFROG", "FLOA", "COFIDIS", "CETELEM", "SOFINCO", "YOUNITED", "ONEY",
    "FRANFINANCE", "CARREFOUR BANQUE", "KLARNA", "ALMA", "SCALAPAY", "MENSUALITE", "ECHEANCE"];

/// Une opération correspond-elle à ce crédit ? (`_matches_loan`)
pub fn correspond_credit(credit: &Ligne, marchand: &str, libelle: &str, montant: f64) -> bool {
    let k = kw(s(credit, "merchant").unwrap_or(""));
    if k.is_empty() {
        return false;
    }
    let km = kw(marchand);
    if !km.contains(&k) && !kw(libelle).contains(&k) && !k.contains(&km) {
        return false;
    }
    match f(credit, "monthly_payment").filter(|m| *m != 0.0) {
        None => true,
        Some(m) => (montant.abs() - m).abs() <= 2f64.max(0.05 * m),
    }
}

fn credit_pour<'a>(credits: &'a [Ligne], marchand: &str, libelle: &str, montant: f64) -> Option<&'a Ligne> {
    credits.iter().find(|l| correspond_credit(l, marchand, libelle, montant))
}

/// Crédits en cours (`list_loans`).
pub fn credits(ctx: &Ctx, aujourdhui: NaiveDate) -> R<Value> {
    let mut out = Vec::new();
    for l in ctx.lignes("SELECT * FROM loans ORDER BY name", &[])? {
        let mut paiements: Vec<Op> = Vec::new();
        if s(&l, "merchant").map(|m| !m.is_empty()).unwrap_or(false) {
            for r in ctx.lignes("SELECT date, merchant, label, amount FROM transactions WHERE amount < 0 AND date > ? ORDER BY date",
                &[valeur_sql(&l["reference_date"])])? {
                let o = Op::de(&r);
                if correspond_credit(&l, &o.marchand, &o.libelle, o.montant) {
                    paiements.push(o);
                }
            }
        }
        let auto = r2(paiements.iter().map(|o| -o.montant).sum::<f64>());
        let rembourse = r2(f(&l, "repaid_initial").unwrap_or(0.0) + auto);
        let total = f(&l, "total_due");
        let reste = total.map(|t| r2(0f64.max(t - rembourse)));
        let mensuel = f(&l, "monthly_payment");
        let fini = reste.map(|r| r <= 0.0).unwrap_or(false);
        let jour = i(&l, "payment_day").filter(|j| *j != 0);
        let nxt = match jour {
            Some(j) if !fini => Some(prochaine_echeance(j, aujourdhui)),
            _ => None,
        };
        let restantes: i64 = match (mensuel.filter(|m| *m != 0.0), reste.filter(|r| *r != 0.0)) {
            (Some(m), Some(r)) => -(((-r) / m).floor()) as i64,
            _ => 0,
        };
        let fin = if restantes != 0 { Some(ajouter_periode(nxt.unwrap_or(aujourdhui), "mensuel", restantes - 1)) } else { None };
        out.push(json!({
            "id": l["id"], "nom": l["name"],
            "montant_total": total.map(r2), "deja_rembourse": rembourse, "reste_a_rembourser": reste,
            "progression": total.filter(|t| *t != 0.0).map(|t| r1(100.0 * rembourse / t)),
            "mensualite": mensuel.filter(|m| *m != 0.0).map(r2),
            "jour_prelevement": l["payment_day"], "mensualites_restantes": restantes,
            "prochaine_echeance": nxt.map(iso), "fin_estimee": fin.map(iso),
            "prelevement_associe": l["merchant"], "remboursements_suivis_auto": auto,
            "dernier_remboursement": paiements.last().map(|o| o.date.clone()),
            "rembourse_le": l["reference_date"], "rembourse_saisi": r2(f(&l, "repaid_initial").unwrap_or(0.0)),
            "note": l["note"], "termine": fini, "montant_a_preciser": total.is_none(),
        }));
    }
    out.sort_by(|a, b| {
        let k = |x: &Value| (x["termine"].as_bool().unwrap(), x["montant_a_preciser"].as_bool().unwrap());
        k(a).cmp(&k(b)).then_with(|| {
            let r = |x: &Value| -x["reste_a_rembourser"].as_f64().unwrap_or(0.0);
            r(a).partial_cmp(&r(b)).unwrap()
        })
    });
    let total_restant: f64 = out.iter().map(|x| x["reste_a_rembourser"].as_f64().unwrap_or(0.0)).sum();
    let total_mens: f64 = out.iter().filter(|x| !x["termine"].as_bool().unwrap()).map(|x| x["mensualite"].as_f64().unwrap_or(0.0)).sum();
    let a_preciser: Vec<Value> = out.iter().filter(|x| x["montant_a_preciser"].as_bool().unwrap()).map(|x| x["nom"].clone()).collect();
    Ok(json!({"credits": out, "total_restant": r2(total_restant), "total_mensualites": r2(total_mens), "montants_a_preciser": a_preciser}))
}

/// Échéances de crédit entre aujourd'hui et « fin » (`loan_installments`).
pub fn echeances(ctx: &Ctx, aujourdhui: NaiveDate, fin: NaiveDate) -> R<Vec<Value>> {
    let mut res = Vec::new();
    for l in credits(ctx, aujourdhui)?["credits"].as_array().unwrap() {
        if l["termine"].as_bool().unwrap() || l["mensualite"].is_null() || l["prochaine_echeance"].is_null() {
            continue;
        }
        let d = date_iso(l["prochaine_echeance"].as_str().unwrap())?;
        if d <= fin {
            res.push(json!({"nom": l["nom"], "date": iso(d), "montant": l["mensualite"], "en_retard": false,
                "credit": true, "libelle": l["prelevement_associe"]}));
        }
    }
    Ok(res)
}

/// Prélèvements réguliers qui ressemblent à des remboursements de crédit.
pub fn candidats(ctx: &Ctx) -> R<Value> {
    let caches: HashSet<String> = ctx.lignes("SELECT merchant FROM loan_candidates_hidden", &[])?.iter().map(|r| st(r, "merchant")).collect();
    let credits = ctx.lignes("SELECT * FROM loans WHERE merchant IS NOT NULL", &[])?;
    let mut res = Vec::new();
    for r in reperer(ctx, true, true)? {
        let m = r["marchand"].as_str().unwrap_or("");
        let lib = r["libelle_exemple"].as_str().unwrap_or("");
        if caches.contains(m) || credit_pour(&credits, m, lib, r["montant"].as_f64().unwrap_or(0.0)).is_some() {
            continue;
        }
        let txt = sans_accents(&format!("{m} {lib}").to_uppercase());
        res.push(json!({"marchand": m, "montant": r["montant"], "actif": r["actif"], "dernier_paiement": r["dernier_paiement"],
            "ressemble_a_un_credit": MOTS_CREDIT.iter().any(|w| txt.contains(w))}));
    }
    res.sort_by(|a, b| {
        let k = |x: &Value| (!x["ressemble_a_un_credit"].as_bool().unwrap(), !x["actif"].as_bool().unwrap());
        k(a).cmp(&k(b)).then_with(|| b["montant"].as_f64().unwrap().partial_cmp(&a["montant"].as_f64().unwrap()).unwrap())
    });
    Ok(json!(res))
}

fn montant_ou_rien(v: &Value) -> R<Option<f64>> {
    if vide(v) { Ok(None) } else { Ok(Some(float_de(v)?.abs())) }
}

/// Crée ou modifie un crédit (`save_loan`).
pub fn enregistrer_credit(ctx: &Ctx, b: &Value) -> R<Value> {
    let nom = b["name"].as_str().unwrap_or("").trim().to_string();
    if nom.is_empty() {
        return Err(Erreur::msg("Le nom du crédit est obligatoire."));
    }
    let total = montant_ou_rien(&b["total_due"])?;
    let mensuel = montant_ou_rien(&b["monthly_payment"])?;
    let deja = montant_ou_rien(&b["repaid"])?.filter(|x| *x != 0.0).unwrap_or(0.0);
    if let Some(t) = total
        && deja > t {
            return Err(Erreur::msg("Le montant déjà remboursé dépasse le montant total."));
        }
    let jour = if vide(&b["payment_day"]) { None } else { Some(int_de(&b["payment_day"])?) };
    if let Some(j) = jour
        && !(1..=31).contains(&j) {
            return Err(Erreur::msg("Le jour de prélèvement doit être entre 1 et 31."));
        }
    let reference = iso(ctx.aujourdhui);
    let marchand = b["merchant"].as_str().map(str::trim).filter(|x| !x.is_empty()).map(String::from);
    let vals = vec![p(nom.as_str()), p_opt_f(total), Sql::Real(deja), p(reference), p_opt_f(mensuel), p_opt_i(jour),
        marchand.map(Sql::Text).unwrap_or(Sql::Null), valeur_sql(&b["note"])];
    let id = if vrai(&b["id"]) {
        let mut v = vals;
        v.push(p(int_de(&b["id"])?));
        ctx.exec("UPDATE loans SET name=?, total_due=?, repaid_initial=?, reference_date=?, monthly_payment=?, payment_day=?, merchant=?, note=? WHERE id=?", &v)?;
        b["id"].clone()
    } else {
        json!(ctx.insert("INSERT INTO loans(name, total_due, repaid_initial, reference_date, monthly_payment, payment_day, merchant, note) \
            VALUES (?,?,?,?,?,?,?,?)", &vals)?)
    };
    Ok(json!({"id": id, "nom": nom}))
}

pub fn cacher_candidat(ctx: &Ctx, marchand: &Value, cache: bool) -> R<Value> {
    if cache {
        ctx.exec("INSERT OR IGNORE INTO loan_candidates_hidden(merchant) VALUES (?)", &[valeur_sql(marchand)])?;
    } else {
        ctx.exec("DELETE FROM loan_candidates_hidden WHERE merchant = ?", &[valeur_sql(marchand)])?;
    }
    Ok(json!({"ok": true}))
}

pub fn supprimer(ctx: &Ctx, table: &str, id: i64) -> R<Value> {
    let n = ctx.exec(&format!("DELETE FROM {table} WHERE id = ?"), &[p(id)])?;
    Ok(json!({"supprimes": n}))
}

fn termes(t: &str) -> Vec<String> {
    kw(t).split('+').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

/// Argent qu'on me doit (`list_debts`).
pub fn dettes(ctx: &Ctx) -> R<Value> {
    let refs = references(ctx)?;
    let mut out = Vec::new();
    for d in ctx.lignes("SELECT * FROM debts ORDER BY person", &[])? {
        let t = termes(s(&d, "keyword").unwrap_or(""));
        let mut paiements: Vec<Op> = Vec::new();
        if !t.is_empty() {
            for r in ctx.lignes("SELECT date, label, merchant, amount FROM transactions WHERE amount > 0 AND date > ? ORDER BY date",
                &[valeur_sql(&d["reference_date"])])? {
                let o = Op::de(&r);
                if t.iter().all(|x| o.txt.contains(x.as_str())) && !refs.iter().any(|x| x.correspond_txt(&o.txt, o.montant)) {
                    paiements.push(o);
                }
            }
        }
        let auto = r2(paiements.iter().map(|o| o.montant).sum::<f64>());
        let total = f(&d, "total").unwrap_or(0.0);
        let rendu = r2(f(&d, "repaid_initial").unwrap_or(0.0) + auto);
        let reste = r2(0f64.max(total - rendu));
        out.push(json!({
            "id": d["id"], "personne": d["person"], "montant_total": r2(total), "deja_rendu": rendu, "reste_du": reste,
            "progression": if total != 0.0 { json!(r1(100.0 * rendu / total)) } else { json!(0) },
            "suivi_auto": d["keyword"], "rendu_auto": auto, "depuis": d["reference_date"],
            "remboursements": paiements.iter().map(|o| json!({"date": o.date, "montant": o.montant})).collect::<Vec<_>>(),
            "note": d["note"], "solde": reste <= 0.0,
        }));
    }
    out.sort_by(|a, b| {
        a["solde"].as_bool().unwrap().cmp(&b["solde"].as_bool().unwrap())
            .then_with(|| b["reste_du"].as_f64().unwrap().partial_cmp(&a["reste_du"].as_f64().unwrap()).unwrap())
    });
    let total: f64 = out.iter().map(|x| x["reste_du"].as_f64().unwrap()).sum();
    Ok(json!({"dettes": out, "total_du": r2(total)}))
}

pub fn enregistrer_dette(ctx: &Ctx, b: &Value) -> R<Value> {
    let personne = b["person"].as_str().unwrap_or("").trim().to_string();
    if personne.is_empty() {
        return Err(Erreur::msg("Indique qui te doit de l'argent."));
    }
    let total = float_de(&b["total"])?.abs();
    let rendu = if vrai(&b["repaid"]) { float_de(&b["repaid"])?.abs() } else { 0.0 };
    if rendu > total {
        return Err(Erreur::msg("Le montant déjà rendu dépasse le total."));
    }
    let mot = b["keyword"].as_str().map(str::trim).filter(|x| !x.is_empty()).map(String::from);
    let vals = vec![p(personne.as_str()), Sql::Real(total), Sql::Real(rendu), p(iso(ctx.aujourdhui)),
        mot.map(Sql::Text).unwrap_or(Sql::Null), valeur_sql(&b["note"])];
    let id = if vrai(&b["id"]) {
        let mut v = vals;
        v.push(p(int_de(&b["id"])?));
        ctx.exec("UPDATE debts SET person=?, total=?, repaid_initial=?, reference_date=?, keyword=?, note=? WHERE id=?", &v)?;
        b["id"].clone()
    } else {
        json!(ctx.insert("INSERT INTO debts(person, total, repaid_initial, reference_date, keyword, note) VALUES (?,?,?,?,?,?)", &vals)?)
    };
    Ok(json!({"id": id, "personne": personne}))
}

/// Dépenses ou rentrées ponctuelles prévues (`planned_list`).
pub fn prevues(ctx: &Ctx) -> R<Vec<Value>> {
    let mut out = Vec::new();
    for pl in ctx.lignes("SELECT * FROM planned ORDER BY date", &[])? {
        let t = termes(s(&pl, "keyword").filter(|x| !x.is_empty()).unwrap_or(s(&pl, "name").unwrap_or("")));
        let signe = i(&pl, "sign").unwrap_or(-1);
        let montant = f(&pl, "amount").unwrap_or(0.0);
        let depuis: String = st(&pl, "created_at").chars().take(10).collect();
        let mut paye = Value::Null;
        for r in ctx.lignes("SELECT date, label, merchant, amount FROM transactions WHERE date >= ? ORDER BY date", &[p(depuis)])? {
            let o = Op::de(&r);
            if (o.montant < 0.0) != (signe < 0) || (o.montant.abs() - montant).abs() > 1.0 {
                continue;
            }
            if t.iter().all(|x| o.txt.contains(x.as_str())) {
                paye = json!(o.date);
                break;
            }
        }
        out.push(json!({
            "id": pl["id"], "nom": pl["name"], "montant": r2(montant), "sens": if signe > 0 { "rentree" } else { "depense" },
            "date": pl["date"], "mot_cle": pl["keyword"], "note": pl["note"], "statut": if paye.is_null() { "prevu" } else { "paye" },
            "paye_le": paye,
        }));
    }
    Ok(out)
}

pub fn enregistrer_prevue(ctx: &Ctx, b: &Value) -> R<Value> {
    let nom = b["name"].as_str().unwrap_or("").trim().to_string();
    if nom.is_empty() {
        return Err(Erreur::msg("Le nom est obligatoire."));
    }
    let montant = float_de(&b["amount"])?.abs();
    let quand = b["date"].as_str().ok_or_else(|| Erreur::Technique("fromisoformat: argument must be str".into()))?;
    date_iso(quand)?;
    let signe = if b.get("sens").and_then(|x| x.as_str()).unwrap_or("depense") == "depense" { -1 } else { 1 };
    let mot = b["keyword"].as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| nom.clone());
    let id = if vrai(&b["id"]) {
        ctx.exec("UPDATE planned SET name=?, amount=?, date=?, keyword=?, note=?, sign=? WHERE id=?", &[p(nom.as_str()), Sql::Real(montant),
            p(quand), p(mot.trim()), valeur_sql(&b["note"]), Sql::Integer(signe), p(int_de(&b["id"])?)])?;
        b["id"].clone()
    } else {
        json!(ctx.insert("INSERT INTO planned(name, amount, sign, date, keyword, created_at, note) VALUES (?,?,?,?,?,?,?)", &[
            p(nom.as_str()), Sql::Real(montant), Sql::Integer(signe), p(quand), p(mot.trim()), p(ctx.iso_maintenant()), valeur_sql(&b["note"])])?)
    };
    Ok(json!({"id": id, "nom": nom}))
}

/// Opérations à venir annoncées par la banque, sauf celles déjà passées sur le compte (`list_coming`).
pub fn a_venir(ctx: &Ctx) -> R<Vec<Value>> {
    let mut out = Vec::new();
    for c in ctx.lignes("SELECT * FROM coming ORDER BY date, id", &[])? {
        let d = date_iso(s(&c, "date").unwrap_or(""))?;
        let passe = ctx.un("SELECT 1 FROM transactions WHERE abs(amount - ?) < 0.01 AND merchant = ? AND date >= ? AND imported_at > ? LIMIT 1",
            &[valeur_sql(&c["amount"]), valeur_sql(&c["merchant"]), p(iso(d - jours(5))), p(st(&c, "fetched_at").replace('T', " "))])?;
        if !passe.is_null() {
            continue;
        }
        out.push(json!({"id": c["id"], "compte": c["account"], "date": c["date"], "libelle": c["label"], "marchand": c["merchant"],
            "montant": c["amount"], "recupere_le": c["fetched_at"]}));
    }
    Ok(out)
}
