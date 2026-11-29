//! Classement des opérations (règles par mots-clés) et onglet Budget.

use crate::analyses::{operations, Filtre};
use crate::base::{est_revenu, est_virement, f, i, p, p_opt_f, s, st, Ctx, Ligne, CATEGORIES_REVENUS, SANS_CATEGORIE, VIREMENTS_INTERNES};
use crate::dates::{bornes, clause};
use crate::texte::{espaces_simples, kw, marchand, r1, r2, sans_accents};
use crate::valeurs::{float_de, vide};
use crate::{Erreur, R};
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const CATEGORIES_PRINCIPALES: &[&str] = &["Logement", "Courses", "Transport", "Restaurants & sorties", "Télécom & internet",
    "Abonnements & streaming", "Assurances & banque", "Santé", "Shopping", "Sport & loisirs", "Impôts & administration",
    "Retraits d'espèces"];

fn hors_budget(c: &str) -> bool {
    est_virement(c) || est_revenu(c)
}

/// Règles de classement, dans l'ordre d'application.
pub fn regles(ctx: &Ctx) -> R<Vec<(String, String)>> {
    Ok(ctx.lignes("SELECT keyword, category FROM rules ORDER BY priority DESC, LENGTH(keyword) DESC", &[])?
        .iter().map(|r| (st(r, "keyword"), st(r, "category"))).collect())
}

/// Catégorie d'une opération selon les règles (`categorize`).
pub fn classer(regles: &[(String, String)], libelle: &str, montant: f64) -> String {
    let haut = format!(" {} ", espaces_simples(&sans_accents(libelle).to_uppercase()));
    let m = format!(" {} ", marchand(libelle));
    for (mot, cat) in regles {
        let mot = mot.to_uppercase();
        if haut.contains(&mot) || m.contains(&mot) {
            if est_revenu(cat) && montant < 0.0 {
                continue;
            }
            return cat.clone();
        }
    }
    if montant > 0.0 { "Revenus".into() } else { SANS_CATEGORIE.into() }
}

/// Reclasse toutes les opérations non classées à la main (`recategorize_all`).
pub fn reclasser_tout(ctx: &Ctx) -> R<usize> {
    let r = regles(ctx)?;
    let lignes = ctx.lignes("SELECT id, label, amount FROM transactions WHERE category_manual = 0", &[])?;
    for l in &lignes {
        let c = classer(&r, &st(l, "label"), f(l, "amount").unwrap_or(0.0));
        ctx.exec("UPDATE transactions SET category = ? WHERE id = ?", &[p(c), p(i(l, "id").unwrap())])?;
    }
    Ok(lignes.len())
}

/// Remplit la liste du tableau Budget la première fois.
pub fn initialiser(ctx: &Ctx) -> R<()> {
    if !ctx.un("SELECT 1 FROM settings WHERE key = 'budget_categories_init'", &[])?.is_null() {
        return Ok(());
    }
    let mut noms: Vec<String> = CATEGORIES_PRINCIPALES.iter().map(|x| x.to_string()).collect();
    let exclues: Vec<&str> = VIREMENTS_INTERNES.iter().chain(CATEGORIES_REVENUS.iter()).cloned().collect();
    let ph = vec!["?"; exclues.len()].join(",");
    let mut v: Vec<Sql> = exclues.iter().map(|x| p(*x)).collect();
    v.push(p(SANS_CATEGORIE));
    for r in ctx.lignes(&format!("SELECT category, SUM(amount) s FROM transactions WHERE amount < 0 AND category NOT IN ({ph}) \
        AND category != ? GROUP BY category ORDER BY s"), &v)? {
        if let Some(c) = s(&r, "category").filter(|c| !c.is_empty())
            && !noms.iter().any(|n| n == c) {
                noms.push(c.to_string());
            }
    }
    let anciens: BTreeMap<String, f64> = ctx.lignes("SELECT * FROM budgets", &[])?.iter()
        .filter_map(|r| Some((st(r, "category"), f(r, "monthly_limit")?))).collect();
    for (pos, n) in noms.iter().enumerate() {
        ctx.exec("INSERT OR IGNORE INTO budget_categories(name, monthly_limit, position) VALUES (?, ?, ?)",
            &[p(n.as_str()), p_opt_f(anciens.get(n).copied()), p(pos as i64)])?;
    }
    ctx.exec("INSERT OR REPLACE INTO settings(key, value) VALUES ('budget_categories_init', '1')", &[])?;
    Ok(())
}

/// Budgets mensuels fixés, par catégorie.
pub fn limites(ctx: &Ctx) -> R<BTreeMap<String, f64>> {
    initialiser(ctx)?;
    Ok(ctx.lignes("SELECT name, monthly_limit FROM budget_categories WHERE monthly_limit IS NOT NULL", &[])?
        .iter().filter_map(|r| Some((st(r, "name"), f(r, "monthly_limit")?))).collect())
}

/// Tableau de l'onglet Budget pour un mois.
pub fn tableau(ctx: &Ctx, mois: &str) -> R<Value> {
    initialiser(ctx)?;
    let (debut, fin) = bornes(ctx.jour_cycle, mois)?;
    let (c, v) = clause(ctx.jour_cycle, Some(&debut), Some(&fin))?;
    // Dépense par catégorie, dans l'ordre de la requête (comme le dictionnaire Python)
    let mut depense: Vec<(Option<String>, f64, Value)> = Vec::new();
    for r in ctx.lignes(&format!("SELECT category, SUM(amount) s, COUNT(*) n FROM transactions WHERE 1=1{c} GROUP BY category"), &v)? {
        depense.push((s(&r, "category").map(String::from), 0f64.max(-f(&r, "s").unwrap_or(0.0)), r["n"].clone()));
    }
    let trouver = |nom: &str| depense.iter().find(|(c, _, _)| c.as_deref() == Some(nom)).map(|(_, d, n)| (*d, n.clone()));
    let mut lignes = Vec::new();
    for r in ctx.lignes("SELECT name, monthly_limit FROM budget_categories ORDER BY position, name", &[])? {
        let nom = st(&r, "name");
        let (dep, n) = trouver(&nom).unwrap_or((0.0, json!(0)));
        let lim = f(&r, "monthly_limit");
        lignes.push(json!({
            "categorie": nom, "budget": lim, "depense": r2(dep), "operations": n,
            "reste": lim.map(|l| r2(l - dep)),
            "progression": lim.filter(|l| *l != 0.0).map(|l| r1(100.0 * dep / l)),
        }));
    }
    let listees: HashSet<String> = lignes.iter().filter_map(|l| l["categorie"].as_str().map(String::from)).collect();
    let mut autres: Vec<Value> = depense.iter()
        .filter(|(c, d, _)| {
            let nom = c.as_deref();
            !nom.map(|x| listees.contains(x)).unwrap_or(false) && !nom.map(hors_budget).unwrap_or(false) && *d > 0.0
        })
        .map(|(c, d, n)| json!({"categorie": c, "depense": r2(*d), "operations": n}))
        .collect();
    autres.sort_by(|a, b| b["depense"].as_f64().unwrap().partial_cmp(&a["depense"].as_f64().unwrap()).unwrap());
    let total_budget: f64 = lignes.iter().map(|l| l["budget"].as_f64().unwrap_or(0.0)).sum();
    let total_dep: f64 = lignes.iter().map(|l| l["depense"].as_f64().unwrap()).sum();
    let dep_avec_budget: f64 = lignes.iter().filter(|l| !l["budget"].is_null()).map(|l| l["depense"].as_f64().unwrap()).sum();
    let total_hors: f64 = autres.iter().map(|a| a["depense"].as_f64().unwrap()).sum();
    Ok(json!({
        "mois": mois, "periode": {"debut": debut, "fin_exclue": fin}, "categories": lignes,
        "hors_budget": autres, "total_hors_budget": r2(total_hors),
        "total_budget": r2(total_budget), "total_depense": r2(total_dep),
        "total_reste": r2(total_budget - dep_avec_budget),
    }))
}

fn existe(ctx: &Ctx, nom: &str) -> R<bool> {
    Ok(!ctx.un("SELECT 1 FROM budget_categories WHERE name = ?", &[p(nom)])?.is_null())
}

/// Ajoute une catégorie, ou modifie son nom et son budget (`save_budget_category`).
pub fn enregistrer_categorie(ctx: &Ctx, nom: &Value, limite: &Value, ancien: &Value) -> R<Value> {
    initialiser(ctx)?;
    let nom = nom.as_str().unwrap_or("").trim().to_string();
    if nom.is_empty() {
        return Err(Erreur::msg("Donne un nom à la catégorie."));
    }
    if hors_budget(&nom) {
        return Err(Erreur::msg(format!("« {nom} » est une catégorie de rentrées ou de virements internes.")));
    }
    let lim = if vide(limite) || float_de(limite)? <= 0.0 { None } else { Some(r2(float_de(limite)?)) };
    let ancien = ancien.as_str().filter(|x| !x.is_empty());
    match ancien {
        None => {
            if existe(ctx, &nom)? {
                return Err(Erreur::msg(format!("La catégorie « {nom} » existe déjà.")));
            }
            let pos = ctx.un("SELECT COALESCE(MAX(position), -1) + 1 FROM budget_categories", &[])?;
            ctx.exec("INSERT INTO budget_categories(name, monthly_limit, position) VALUES (?, ?, ?)",
                &[p(nom.as_str()), p_opt_f(lim), p(pos.as_i64().unwrap_or(0))])?;
        }
        Some(ancien) => {
            if !existe(ctx, ancien)? {
                return Err(Erreur::msg(format!("Catégorie inconnue : {ancien}")));
            }
            if nom != ancien {
                if ancien == SANS_CATEGORIE {
                    return Err(Erreur::msg(format!("« {ancien} » ne peut pas être renommée.")));
                }
                if existe(ctx, &nom)? {
                    return Err(Erreur::msg(format!("La catégorie « {nom} » existe déjà.")));
                }
                for sql in ["UPDATE budget_categories SET name = ? WHERE name = ?", "UPDATE transactions SET category = ? WHERE category = ?",
                    "UPDATE OR IGNORE rules SET category = ? WHERE category = ?"] {
                    ctx.exec(sql, &[p(nom.as_str()), p(ancien)])?;
                }
                ctx.exec("DELETE FROM rules WHERE category = ?", &[p(ancien)])?;
                ctx.exec("UPDATE manual_subscriptions SET category = ? WHERE category = ?", &[p(nom.as_str()), p(ancien)])?;
                ctx.exec("DELETE FROM budgets WHERE category = ?", &[p(ancien)])?;
            }
            ctx.exec("UPDATE budget_categories SET monthly_limit = ? WHERE name = ?", &[p_opt_f(lim), p(nom.as_str())])?;
        }
    }
    Ok(json!({"categorie": nom, "budget": lim}))
}

/// Fenêtre de détail d'une catégorie.
pub fn detail(ctx: &Ctx, nom: &str, mois: &str, recherche: Option<&str>) -> R<Value> {
    initialiser(ctx)?;
    let (debut, fin) = bornes(ctx.jour_cycle, mois)?;
    let r = ctx.ligne("SELECT monthly_limit FROM budget_categories WHERE name = ?", &[p(nom)])?;
    let lim = r.as_ref().and_then(|r| f(r, "monthly_limit"));
    let ops = operations(ctx, &Filtre { debut: Some(&debut), fin: Some(&fin), categorie: Some(nom), limite: 2000, ..Default::default() })?;
    let dep = r2(0f64.max(-ops.iter().map(|o| f(o, "amount").unwrap_or(0.0)).sum::<f64>()));
    let mots: Vec<Value> = ctx.lignes("SELECT keyword, priority FROM rules WHERE category = ? ORDER BY priority DESC, keyword", &[p(nom)])?
        .iter().map(|r| json!({"mot_cle": st(r, "keyword").trim(), "perso": i(r, "priority").unwrap_or(0) > 0})).collect();
    let rech = recherche.map(str::trim).filter(|x| !x.is_empty());
    let mut cand = match rech {
        Some(q) => operations(ctx, &Filtre { recherche: Some(q), max: Some(-0.0001), limite: 400, ..Default::default() })?,
        None => operations(ctx, &Filtre { debut: Some(&debut), fin: Some(&fin), max: Some(-0.0001), limite: 2000, ..Default::default() })?,
    };
    cand.retain(|c| {
        let cat = s(c, "category");
        cat != Some(nom) && !cat.map(hors_budget).unwrap_or(false)
    });
    if rech.is_none() {
        cand.sort_by_key(|c| s(c, "category") != Some(SANS_CATEGORIE));
    }
    cand.truncate(200);
    Ok(json!({
        "categorie": nom, "dans_le_tableau": r.is_some(), "mois": mois, "periode": {"debut": debut, "fin_exclue": fin},
        "budget": lim, "depense": dep, "reste": lim.map(|l| r2(l - dep)),
        "operations": ops, "mots_cles": mots, "a_ajouter": cand,
    }))
}

fn mot_cle_propre(mot: &str) -> R<String> {
    let k = kw(mot);
    if k.chars().count() < 3 {
        return Err(Erreur::msg("Le mot-clé doit faire au moins 3 caractères."));
    }
    Ok(k)
}

/// Toute opération dont le libellé contient ce mot-clé ira dans la catégorie.
pub fn ajouter_mot_cle(ctx: &Ctx, categorie: &str, mot: &str) -> R<Value> {
    let k = mot_cle_propre(mot)?;
    let avant: Vec<Value> = ctx.lignes("SELECT category FROM rules WHERE keyword = ? AND category != ?", &[p(k.as_str()), p(categorie)])?
        .iter().map(|r| r["category"].clone()).collect();
    ctx.exec("DELETE FROM rules WHERE keyword = ? AND category != ?", &[p(k.as_str()), p(categorie)])?;
    ctx.exec("INSERT OR REPLACE INTO rules(keyword, category, priority) VALUES (?, ?, 10)", &[p(k.as_str()), p(categorie)])?;
    reclasser_tout(ctx)?;
    let like = format!("%{k}%");
    let n = ctx.un("SELECT COUNT(*) FROM transactions WHERE category = ? AND (UPPER(label) LIKE ? OR merchant LIKE ?)",
        &[p(categorie), p(like.as_str()), p(like.as_str())])?;
    Ok(json!({"mot_cle": k, "categorie": categorie, "operations": n, "avant": avant}))
}

pub fn retirer_mot_cle(ctx: &Ctx, categorie: &str, mot: &Value) -> R<Value> {
    let brut = mot.as_str().unwrap_or("");
    ctx.exec("DELETE FROM rules WHERE category = ? AND TRIM(UPPER(keyword)) = ?",
        &[p(categorie), p(espaces_simples(&brut.to_uppercase()).trim())])?;
    reclasser_tout(ctx)?;
    Ok(json!({"supprime": mot, "categorie": categorie}))
}

/// Range une dépense dans une catégorie ; « toujours » : aussi celles du même marchand, et les prochaines.
pub fn ranger(ctx: &Ctx, id: i64, categorie: &str, toujours: bool) -> R<Value> {
    let r = ctx.ligne("SELECT merchant FROM transactions WHERE id = ?", &[p(id)])?
        .ok_or_else(|| Erreur::msg(format!("Opération {id} introuvable")))?;
    if !toujours {
        ctx.exec("UPDATE transactions SET category = ?, category_manual = 1 WHERE id = ?", &[p(categorie), p(id)])?;
        return Ok(json!({"operations": 1, "categorie": categorie}));
    }
    let m = st(&r, "merchant");
    let res = ajouter_mot_cle(ctx, categorie, &m)?;
    let n = ctx.exec("UPDATE transactions SET category = ?, category_manual = 0 WHERE merchant = ?", &[p(categorie), p(m.as_str())])?;
    Ok(json!({"operations": n, "categorie": categorie, "mot_cle": res["mot_cle"], "avant": res["avant"]}))
}

pub fn supprimer_categorie(ctx: &Ctx, nom: &str) -> R<Value> {
    initialiser(ctx)?;
    ctx.exec("DELETE FROM budget_categories WHERE name = ?", &[p(nom)])?;
    ctx.exec("DELETE FROM budgets WHERE category = ?", &[p(nom)])?;
    Ok(json!({"supprimee": nom}))
}

/// Budget mensuel d'une catégorie (vide ou 0 = pas de budget).
pub fn fixer_budget(ctx: &Ctx, categorie: &str, limite: &Value) -> R<()> {
    initialiser(ctx)?;
    let lim = if limite.is_null() || float_de(limite)? <= 0.0 { None } else { Some(float_de(limite)?) };
    if existe(ctx, categorie)? {
        ctx.exec("UPDATE budget_categories SET monthly_limit = ? WHERE name = ?", &[p_opt_f(lim), p(categorie)])?;
    } else if let Some(l) = lim {
        let pos = ctx.un("SELECT COALESCE(MAX(position), -1) + 1 FROM budget_categories", &[])?;
        ctx.exec("INSERT INTO budget_categories(name, monthly_limit, position) VALUES (?, ?, ?)",
            &[p(categorie), Sql::Real(l), p(pos.as_i64().unwrap_or(0))])?;
    }
    Ok(())
}

/// Change la catégorie d'une opération (`set_category`).
pub fn changer_categorie(ctx: &Ctx, id: i64, categorie: &Value, tout_le_marchand: bool, creer_regle: bool) -> R<Value> {
    let r: Ligne = ctx.ligne("SELECT merchant FROM transactions WHERE id = ?", &[p(id)])?
        .ok_or_else(|| Erreur::msg(format!("Opération {id} introuvable")))?;
    let cat = crate::valeurs::texte(categorie);
    let cat_sql = cat.clone().map(Sql::Text).unwrap_or(Sql::Null);
    let n = if tout_le_marchand {
        ctx.exec("UPDATE transactions SET category = ?, category_manual = 1 WHERE merchant = ?", &[cat_sql.clone(), p(st(&r, "merchant"))])?
    } else {
        ctx.exec("UPDATE transactions SET category = ?, category_manual = 1 WHERE id = ?", &[cat_sql.clone(), p(id)])?
    };
    if creer_regle {
        ctx.exec("INSERT OR IGNORE INTO rules(keyword, category, priority) VALUES (?, ?, 10)", &[p(st(&r, "merchant")), cat_sql])?;
    }
    Ok(json!({"modifiees": n, "marchand": r["merchant"], "categorie": categorie}))
}

pub fn ajouter_regle(ctx: &Ctx, mot: &str, categorie: &str) -> R<Value> {
    let haut = mot.to_uppercase();
    ctx.exec("INSERT OR IGNORE INTO rules(keyword, category, priority) VALUES (?, ?, 10)", &[p(haut.as_str()), p(categorie)])?;
    let n = reclasser_tout(ctx)?;
    Ok(json!({"regle": haut, "categorie": categorie, "recategorisees": n}))
}
