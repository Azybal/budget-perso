//! Réglages, « À propos », export CSV et sauvegarde.

use crate::base::{p, Ctx};
use crate::texte::{float_py, int_py, r2, repr_float, arrondi_entier};
use crate::valeurs::{float_de, int_de, str_py, vrai};
use crate::{Erreur, R};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

pub const DEFAUTS: &[(&str, &str)] = &[
    ("estimation_depenses", "aucune"),
    ("budget_quotidien_mensuel", "895"),
    ("jour_debut_mois", "1"),
    ("theme", "auto"),
    ("accent", "bleu"),
    ("taille_texte", "normale"),
    ("animations", "oui"),
    ("effet_verre", "oui"),
    ("centimes", "oui"),
    ("depenses_rouge", "oui"),
    ("mode_discret", "non"),
    ("onglet_demarrage", "dash"),
    ("prenom", ""),
    ("seuil_alerte_budget", "90"),
    ("alerte_solde_bas", ""),
    ("prelevements_affiches", "8"),
    ("arret_abonnement_mois", "2"),
    ("sync_auto", "6h"),
];

const CHOIX: &[(&str, &[&str])] = &[
    ("estimation_depenses", &["aucune", "habitudes", "budget"]),
    ("theme", &["auto", "clair", "sombre"]),
    ("accent", &["bleu", "violet", "rose", "orange", "vert", "graphite"]),
    ("taille_texte", &["petite", "normale", "grande"]),
    ("animations", &["oui", "non"]),
    ("effet_verre", &["oui", "non"]),
    ("centimes", &["oui", "non"]),
    ("depenses_rouge", &["oui", "non"]),
    ("mode_discret", &["oui", "non"]),
    ("onglet_demarrage", &["dash", "solde", "budget", "subs", "credits"]),
    ("prelevements_affiches", &["5", "8", "12", "20"]),
    ("arret_abonnement_mois", &["1", "2", "3", "6"]),
    ("sync_auto", &["off", "6h", "ouverture"]),
];

pub const AFFICHAGE: &[&str] = &["theme", "accent", "taille_texte", "animations", "effet_verre", "centimes", "depenses_rouge",
    "mode_discret", "prelevements_affiches"];

/// Valeur d'un réglage (enregistrée, sinon par défaut) — `get_setting`.
pub fn lire(ctx: &Ctx, cle: &str) -> Option<String> {
    let v = ctx.un("SELECT value FROM settings WHERE key = ?", &[p(cle)]).ok()?;
    match v {
        Value::String(s) => Some(s),
        Value::Null => {
            let existe = ctx.un("SELECT 1 FROM settings WHERE key = ?", &[p(cle)]).ok()?;
            if existe.is_null() { DEFAUTS.iter().find(|(k, _)| *k == cle).map(|(_, v)| v.to_string()) } else { None }
        }
        autre => Some(str_py(&autre)),
    }
}

pub fn tous(ctx: &Ctx) -> Value {
    let mut m = serde_json::Map::new();
    for (k, _) in DEFAUTS {
        m.insert(k.to_string(), lire(ctx, k).map(Value::String).unwrap_or(Value::Null));
    }
    Value::Object(m)
}

fn hexa_couleur(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// `set_setting` : mêmes contrôles et mêmes transformations que le moteur Python.
pub fn ecrire(ctx: &mut Ctx, cle: &str, valeur: &Value) -> R<Value> {
    if !DEFAUTS.iter().any(|(k, _)| *k == cle) {
        return Err(Erreur::msg(format!("Réglage inconnu : {cle}")));
    }
    if cle == "estimation_depenses" && !matches!(valeur.as_str(), Some("aucune" | "habitudes" | "budget")) {
        return Err(Erreur::msg("Mode d'estimation inconnu"));
    }
    let texte = str_py(valeur);
    let mut v = valeur.clone();
    if cle == "accent" && hexa_couleur(&texte) {
        v = json!(texte.to_lowercase());
    } else if let Some((_, choix)) = CHOIX.iter().find(|(k, _)| *k == cle)
        && !choix.contains(&texte.as_str()) {
            return Err(Erreur::msg(format!("Valeur inconnue pour « {cle} »")));
        }
    match cle {
        "prenom" => {
            let base = if vrai(valeur) { str_py(valeur) } else { String::new() };
            v = json!(base.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(30).collect::<String>());
        }
        "seuil_alerte_budget" => {
            let n = float_de(valeur)?.trunc() as i64;
            v = json!(n.to_string());
            if !(50..=100).contains(&n) {
                return Err(Erreur::msg("Le seuil d'alerte doit être entre 50 et 100 %."));
            }
        }
        "alerte_solde_bas" => {
            v = if texte.trim().is_empty() {
                json!("")
            } else {
                let x = float_py(&texte.replace(',', "."))
                    .ok_or_else(|| Erreur::Technique(format!("could not convert string to float: '{texte}'")))?;
                json!(repr_float(r2(x)))
            };
        }
        "budget_quotidien_mensuel" => v = json!(repr_float(float_de(valeur)?.abs())),
        "jour_debut_mois" => {
            let n = int_de(valeur)?;
            v = json!(n.to_string());
            if !(1..=28).contains(&n) {
                return Err(Erreur::msg("Le mois doit commencer entre le 1er et le 28."));
            }
            ctx.jour_cycle = n as u32;
        }
        _ => {}
    }
    ctx.exec("INSERT OR REPLACE INTO settings(key, value) VALUES (?, ?)", &[p(cle), p(str_py(&v))])?;
    let mut m = serde_json::Map::new();
    m.insert(cle.to_string(), v);
    Ok(Value::Object(m))
}

pub fn reinitialiser(ctx: &Ctx, cles: &Value) -> R<Value> {
    let cles: Vec<String> = cles
        .as_array()
        .map(|a| a.iter().filter_map(|k| k.as_str()).filter(|k| AFFICHAGE.contains(k)).map(String::from).collect())
        .unwrap_or_default();
    for k in &cles {
        ctx.exec("DELETE FROM settings WHERE key = ?", &[p(k.as_str())])?;
    }
    Ok(json!({ "reinitialises": cles }))
}

/// Chiffres de la page « À propos ».
pub fn a_propos(ctx: &Ctx) -> R<Value> {
    let r = ctx.ligne("SELECT COUNT(*) n, MIN(date) a, MAX(date) b FROM transactions", &[])?.unwrap();
    let taille = std::fs::metadata(&ctx.chemin).map(|m| m.len()).unwrap_or(0);
    let compte = |t: &str| ctx.un(&format!("SELECT COUNT(*) FROM {t}"), &[]);
    Ok(json!({
        "operations": r["n"], "premiere": r["a"], "derniere": r["b"],
        "comptes": compte("accounts")?, "mensualites": compte("manual_subscriptions")?,
        "credits": compte("loans")?, "regles": compte("rules")?,
        "taille_ko": arrondi_entier(taille as f64 / 1024.0),
    }))
}

fn normaliser(chemin: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in chemin.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            autre => out.push(autre.as_os_str()),
        }
    }
    out
}

/// Chemin de destination choisi par l'utilisateur (`_target`).
fn destination(ctx: &Ctx, chemin: &Value, ext: &str) -> R<PathBuf> {
    let brut = if chemin.is_null() { String::new() } else { str_py(chemin) };
    let mut brut = if let Some(reste) = brut.strip_prefix('~') {
        format!("{}{}", std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default(), reste)
    } else {
        brut
    };
    if !brut.to_lowercase().ends_with(ext) {
        brut.push_str(ext);
    }
    let p = Path::new(&brut);
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    let abs = normaliser(&abs);
    if !abs.parent().map(|d| d.is_dir()).unwrap_or(false) {
        return Err(Erreur::msg("Dossier introuvable."));
    }
    let donnees = normaliser(ctx.chemin.parent().unwrap_or(Path::new(".")));
    let donnees = if donnees.is_absolute() { donnees } else { normaliser(&std::env::current_dir().unwrap_or_default().join(&donnees)) };
    if abs.starts_with(&donnees) {
        return Err(Erreur::msg("Choisis un autre dossier que celui des données du logiciel."));
    }
    Ok(abs)
}

fn champ_csv(s: &str) -> String {
    if s.contains([';', '"', '\r', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// Exporte toutes les opérations en CSV (séparateur « ; », BOM UTF-8 pour Excel).
pub fn exporter_csv(ctx: &Ctx, chemin: &Value) -> R<Value> {
    let dest = destination(ctx, chemin, ".csv")?;
    let lignes = ctx.lignes("SELECT t.date d, a.name c, t.label l, t.merchant m, t.category k, t.amount x, t.note n \
        FROM transactions t JOIN accounts a ON a.id = t.account_id ORDER BY t.date, t.id", &[])?;
    let mut txt = String::from("\u{feff}Date;Compte;Libellé;Marchand;Catégorie;Montant;Note\r\n");
    let t = |v: &Value| if v.is_null() { String::new() } else { str_py(v) };
    for r in &lignes {
        let montant = format!("{:.2}", r["x"].as_f64().unwrap_or(0.0)).replace('.', ",");
        let champs = [t(&r["d"]), t(&r["c"]), t(&r["l"]), t(&r["m"]), t(&r["k"]), montant, t(&r["n"])];
        txt += &champs.iter().map(|c| champ_csv(c)).collect::<Vec<_>>().join(";");
        txt += "\r\n";
    }
    std::fs::write(&dest, txt).map_err(|e| Erreur::Technique(e.to_string()))?;
    Ok(json!({"fichier": dest.file_name().unwrap().to_string_lossy(), "operations": lignes.len()}))
}

/// Copie complète et cohérente de la base.
pub fn sauvegarder(ctx: &Ctx, chemin: &Value) -> R<Value> {
    let dest = destination(ctx, chemin, ".db")?;
    if dest.exists() {
        std::fs::remove_file(&dest).map_err(|e| Erreur::Technique(e.to_string()))?;
    }
    let mut cible = rusqlite::Connection::open(&dest)?;
    {
        let b = rusqlite::backup::Backup::new(&ctx.conn, &mut cible)?;
        b.run_to_completion(256, std::time::Duration::from_millis(0), None)?;
    }
    drop(cible);
    let taille = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    Ok(json!({"fichier": dest.file_name().unwrap().to_string_lossy(), "taille_ko": arrondi_entier(taille as f64 / 1024.0)}))
}

#[allow(dead_code)]
fn _inutilise() -> Option<i64> {
    int_py("0")
}
