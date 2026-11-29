//! Lectures : mois, opérations, résumé du mois, historique, marchands, comptes, catégories.

use crate::base::{est_virement, f, p, s, Ctx, REGLES_PAR_DEFAUT, SANS_CATEGORIE, VIREMENTS_INTERNES};
use crate::dates::{bornes, clause, cycle, cycle_operation, date_debut, date_iso, iso};
use crate::texte::{r1, r2};
use crate::R;
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn mois(ctx: &Ctx) -> R<Value> {
    let mut m = BTreeSet::new();
    for l in ctx.lignes("SELECT DISTINCT date FROM transactions", &[])? {
        m.insert(cycle(ctx.jour_cycle, date_debut(s(&l, "date").unwrap_or(""))?));
    }
    Ok(json!(m.into_iter().rev().collect::<Vec<_>>()))
}

#[derive(Default)]
pub struct Filtre<'a> {
    pub debut: Option<&'a str>,
    pub fin: Option<&'a str>,
    pub categorie: Option<&'a str>,
    pub recherche: Option<&'a str>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub compte: Option<&'a str>,
    pub limite: i64,
}

/// Opérations filtrées (`list_transactions`), les plus récentes d'abord.
pub fn operations(ctx: &Ctx, fl: &Filtre) -> R<Vec<serde_json::Map<String, Value>>> {
    let mut q = String::from("SELECT t.id, t.date, t.label, t.merchant, t.amount, t.category, t.note, a.name AS account \
        FROM transactions t JOIN accounts a ON a.id = t.account_id WHERE 1=1");
    let (c, mut v) = clause(ctx.jour_cycle, fl.debut, fl.fin)?;
    q += &c;
    if let Some(cat) = fl.categorie.filter(|x| !x.is_empty()) {
        q += " AND t.category = ?";
        v.push(p(cat));
    }
    if let Some(cpt) = fl.compte.filter(|x| !x.is_empty()) {
        q += " AND a.name = ?";
        v.push(p(cpt));
    }
    if let Some(r) = fl.recherche.filter(|x| !x.is_empty()) {
        q += " AND (t.label LIKE ? OR t.merchant LIKE ? OR t.note LIKE ?)";
        for _ in 0..3 {
            v.push(p(format!("%{r}%")));
        }
    }
    if let Some(x) = fl.min {
        q += " AND t.amount >= ?";
        v.push(Sql::Real(x));
    }
    if let Some(x) = fl.max {
        q += " AND t.amount <= ?";
        v.push(Sql::Real(x));
    }
    q += " ORDER BY t.date DESC, t.id DESC LIMIT ?";
    v.push(Sql::Integer(fl.limite));
    ctx.lignes(&q, &v)
}

/// Résumé d'un mois : rentrées, dépenses, dépenses par catégorie, dépenses depuis le dernier salaire.
pub fn resume(ctx: &Ctx, mois: Option<&str>) -> R<Value> {
    let (debut, fin) = match mois {
        Some(m) => {
            let (d, f) = bornes(ctx.jour_cycle, m)?;
            (Some(d), Some(f))
        }
        None => (None, None),
    };
    let (c, v) = clause(ctx.jour_cycle, debut.as_deref(), fin.as_deref())?;
    let budgets = crate::budget::limites(ctx)?;
    let (mut rentrees, mut depenses, mut virements) = (0.0f64, 0.0f64, 0.0f64);
    let mut cats: Vec<serde_json::Map<String, Value>> = Vec::new();
    for r in ctx.lignes(&format!("SELECT category, SUM(amount) s, COUNT(*) n FROM transactions WHERE 1=1{c} GROUP BY category"), &v)? {
        let cat = s(&r, "category").map(String::from);
        let somme = f(&r, "s").unwrap_or(0.0);
        if cat.as_deref().map(est_virement).unwrap_or(false) {
            virements += somme;
            continue;
        }
        if somme >= 0.0 {
            rentrees += somme;
        } else {
            depenses += -somme;
            let mut m = serde_json::Map::new();
            m.insert("categorie".into(), json!(cat));
            m.insert("depense".into(), json!(r2(-somme)));
            m.insert("operations".into(), r["n"].clone());
            m.insert("budget".into(), cat.as_ref().and_then(|c| budgets.get(c)).map(|x| json!(x)).unwrap_or(Value::Null));
            cats.push(m);
        }
    }
    cats.sort_by(|a, b| b["depense"].as_f64().unwrap().partial_cmp(&a["depense"].as_f64().unwrap()).unwrap());
    for c in cats.iter_mut() {
        let part = if depenses != 0.0 { json!(r1(100.0 * c["depense"].as_f64().unwrap() / depenses)) } else { json!(0) };
        c.insert("part".into(), part);
    }
    let mut depuis_salaire = Value::Null;
    if let Some(m) = mois
        && m == cycle(ctx.jour_cycle, ctx.aujourdhui) {
            let d = ctx.un("SELECT MAX(date) FROM transactions WHERE category = 'Salaire' AND amount > 0 AND date <= ?",
                &[p(iso(ctx.aujourdhui))])?;
            if let Some(d) = d.as_str().filter(|x| !x.is_empty()) {
                let d10: String = d.chars().take(10).collect();
                let mut params = vec![p(d10.clone())];
                params.extend(VIREMENTS_INTERNES.iter().map(|x| p(*x)));
                let ph = vec!["?"; VIREMENTS_INTERNES.len()].join(",");
                let tot = ctx.un(&format!("SELECT SUM(amount) FROM transactions WHERE amount < 0 AND date >= ? AND category NOT IN ({ph})"),
                    &params)?.as_f64().unwrap_or(0.0);
                depuis_salaire = json!({"date": d10, "depenses": r2(-tot)});
            }
        }
    Ok(json!({
        "periode": {"debut": debut, "fin_exclue": fin},
        "depuis_salaire": depuis_salaire,
        "revenus": r2(rentrees),
        "depenses": r2(depenses),
        "solde": r2(rentrees - depenses),
        "epargne_et_virements_internes": r2(virements),
        "par_categorie": cats,
    }))
}

/// Rentrées et dépenses des derniers mois budgétaires (`monthly_history`).
pub fn historique(ctx: &Ctx, nb: i64) -> R<Value> {
    let mut agg: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for r in ctx.lignes("SELECT date, amount, category FROM transactions", &[])? {
        let cat = s(&r, "category");
        if cat.map(est_virement).unwrap_or(false) {
            continue;
        }
        let montant = f(&r, "amount").unwrap_or(0.0);
        let k = cycle_operation(ctx.jour_cycle, date_iso(s(&r, "date").unwrap_or(""))?, cat, montant);
        let e = agg.entry(k).or_insert((0.0, 0.0));
        if montant > 0.0 {
            e.0 += montant;
        } else {
            e.1 -= montant;
        }
    }
    let n = agg.len() as i64;
    let depart = if nb == 0 { 0 } else if nb > 0 { (n - nb).max(0) } else { (-nb).min(n) };
    Ok(json!(agg.iter().skip(depart as usize).map(|(k, (r, d))| json!({"mois": k, "revenus": r2(*r), "depenses": r2(*d)})).collect::<Vec<_>>()))
}

/// Principaux marchands où part l'argent (`top_merchants`).
pub fn marchands(ctx: &Ctx, debut: Option<&str>, fin: Option<&str>, limite: i64) -> R<Value> {
    let ph = vec!["?"; VIREMENTS_INTERNES.len()].join(",");
    let mut q = format!("SELECT merchant, SUM(-amount) total, COUNT(*) n FROM transactions WHERE amount < 0 AND category NOT IN ({ph})");
    let mut v: Vec<Sql> = VIREMENTS_INTERNES.iter().map(|x| p(*x)).collect();
    if let Some(d) = debut.filter(|x| !x.is_empty()) {
        q += " AND date >= ?";
        v.push(p(d));
    }
    if let Some(e) = fin.filter(|x| !x.is_empty()) {
        q += " AND date < ?";
        v.push(p(e));
    }
    q += " GROUP BY merchant ORDER BY total DESC LIMIT ?";
    v.push(Sql::Integer(limite));
    Ok(json!(ctx.lignes(&q, &v)?.iter()
        .map(|r| json!({"marchand": r["merchant"], "total": r2(f(r, "total").unwrap_or(0.0)), "operations": r["n"]}))
        .collect::<Vec<_>>()))
}

pub fn comptes(ctx: &Ctx) -> R<Value> {
    Ok(json!(ctx.lignes("SELECT a.name, a.source, a.balance AS solde, a.balance_at AS solde_au, COUNT(t.id) operations, \
        ROUND(SUM(t.amount), 2) cumul, MIN(t.date) premiere, MAX(t.date) derniere FROM accounts a \
        LEFT JOIN transactions t ON t.account_id = a.id GROUP BY a.id", &[])?))
}

pub fn categories(ctx: &Ctx) -> R<Value> {
    let mut c: BTreeSet<String> = REGLES_PAR_DEFAUT.iter().map(|(k, _)| k.to_string()).collect();
    c.insert(SANS_CATEGORIE.to_string());
    for sql in ["SELECT DISTINCT category FROM rules", "SELECT name FROM budget_categories",
        "SELECT DISTINCT category FROM transactions WHERE category IS NOT NULL"] {
        for r in ctx.lignes(sql, &[])? {
            if let Some(x) = r.values().next().and_then(|v| v.as_str()) {
                c.insert(x.to_string());
            }
        }
    }
    Ok(json!(c.into_iter().collect::<Vec<_>>()))
}
