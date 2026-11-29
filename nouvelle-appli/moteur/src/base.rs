//! Base SQLite : ouverture, tables, migrations (identiques au moteur Python), outils de lecture.

use crate::texte::{marchand, sans_accents};
use crate::{Erreur, R};
use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const SANS_CATEGORIE: &str = "À classer";
pub const VERSION_LIBELLES: i64 = 2;
pub const VIREMENTS_INTERNES: &[&str] = &["Épargne & virements internes"];
pub const CATEGORIES_REVENUS: &[&str] = &["Revenus", "Salaire"];

pub fn est_virement(c: &str) -> bool {
    VIREMENTS_INTERNES.contains(&c)
}
pub fn est_revenu(c: &str) -> bool {
    CATEGORIES_REVENUS.contains(&c)
}

pub const REGLES_PAR_DEFAUT: &[(&str, &[&str])] = &[
    ("Courses", &["CARREFOUR", "LECLERC", "AUCHAN", "LIDL", "INTERMARCHE", "MONOPRIX", "FRANPRIX", "CASINO", "ALDI", "SUPER U",
        "HYPER U", "PICARD", "BIOCOOP", "NATURALIA", "GRAND FRAIS", "NETTO", "PRIMEUR", "BOULANGERIE"]),
    ("Restaurants & sorties", &["RESTAURANT", "UBER EATS", "UBER *EATS", "DELIVEROO", "JUST EAT", "MCDONALD", "BURGER KING",
        "KFC", "STARBUCKS", "BRASSERIE", "CAFE", "BAR ", "SUSHI", "PIZZA"]),
    ("Transport", &["SNCF", "RATP", "NAVIGO", "UBER", "BOLT", "BLABLACAR", "TOTAL", "ESSO", "SHELL", "BP ", "AVIA", "PEAGE",
        "VINCI", "SANEF", "APRR", "PARKING", "LIME", "TIER", "OUIGO", "TRAINLINE", "AIR FRANCE", "EASYJET", "RYANAIR"]),
    ("Logement", &["LOYER", "EDF", "ENGIE", "TOTALENERGIES", "VEOLIA", "SUEZ", "EAU DE", "SYNDIC", "FONCIA", "NEXITY",
        "ASSURANCE HABITATION", "TAXE FONCIERE"]),
    ("Télécom & internet", &["FREE MOBILE", "FREE TELECOM", "ORANGE", "SFR", "BOUYGUES", "SOSH", "RED BY SFR", "B&YOU"]),
    ("Abonnements & streaming", &["NETFLIX", "SPOTIFY", "DEEZER", "DISNEY", "CANAL+", "CANAL +", "AMAZON PRIME", "PRIME VIDEO",
        "APPLE.COM", "APPLE COM", "ICLOUD", "YOUTUBE", "GOOGLE", "MICROSOFT", "ADOBE", "DROPBOX", "ANTHROPIC", "CLAUDE.AI",
        "OPENAI", "CHATGPT", "MAX ", "PARAMOUNT", "CRUNCHYROLL", "AUDIBLE", "KINDLE", "PLAYSTATION", "XBOX", "NINTENDO",
        "STEAM", "NOTION"]),
    ("Santé", &["PHARMACIE", "DOCTOLIB", "MEDECIN", "DENTISTE", "OPTIC", "MUTUELLE", "LABORATOIRE", "HOPITAL", "KINE", "CPAM"]),
    ("Sport & loisirs", &["BASIC FIT", "BASIC-FIT", "FITNESS PARK", "DECATHLON", "ON AIR", "CINEMA", "UGC", "PATHE",
        "GAUMONT", "FNAC", "CULTURA", "TICKETMASTER"]),
    ("Shopping", &["AMAZON", "AMZN", "ZALANDO", "VINTED", "LEBONCOIN", "IKEA", "H&M", "ZARA", "UNIQLO", "SEPHORA",
        "LEROY MERLIN", "CASTORAMA", "DARTY", "BOULANGER", "ALIEXPRESS", "SHEIN", "TEMU", "APPLE STORE"]),
    ("Assurances & banque", &["ASSURANCE", "AXA", "MAIF", "MACIF", "MATMUT", "ALLIANZ", "GROUPAMA", "FRAIS", "COTISATION",
        "COMMISSION", "AGIOS"]),
    ("Impôts & administration", &["DGFIP", "IMPOT", "TRESOR PUBLIC", "AMENDE", "ANTAI", "URSSAF"]),
    ("Retraits d'espèces", &["RETRAIT DAB", "RETRAIT", "DAB "]),
    ("Revenus", &["SALAIRE", "VIR SALAIRE", "PAIE", "CAF ", "POLE EMPLOI", "FRANCE TRAVAIL", "REMBOURSEMENT", "VIREMENT RECU"]),
    ("Épargne & virements internes", &["VIR LIVRET", "LIVRET A", "LDDS", "PEA", "ASSURANCE VIE", "VIREMENT INTERNE",
        "VIR INTERNE", "EPARGNE"]),
];

const DDL_CREDITS: &str = "CREATE TABLE IF NOT EXISTS loans (
    id INTEGER PRIMARY KEY, name TEXT NOT NULL, total_due REAL, repaid_initial REAL NOT NULL DEFAULT 0,
    reference_date TEXT NOT NULL, monthly_payment REAL, payment_day INTEGER, merchant TEXT, note TEXT);";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS coming (id INTEGER PRIMARY KEY, account TEXT NOT NULL, date TEXT NOT NULL, label TEXT NOT NULL,
    merchant TEXT NOT NULL, amount REAL NOT NULL, fetched_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS debts (id INTEGER PRIMARY KEY, person TEXT NOT NULL, total REAL NOT NULL,
    repaid_initial REAL NOT NULL DEFAULT 0, reference_date TEXT NOT NULL, keyword TEXT, note TEXT);
CREATE TABLE IF NOT EXISTS planned (id INTEGER PRIMARY KEY, name TEXT NOT NULL, amount REAL NOT NULL,
    sign INTEGER NOT NULL DEFAULT -1, date TEXT NOT NULL, keyword TEXT, created_at TEXT NOT NULL, note TEXT);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE IF NOT EXISTS loan_candidates_hidden (merchant TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS accounts (id INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL, source TEXT DEFAULT 'import',
    created_at TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS transactions (id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id),
    date TEXT NOT NULL, label TEXT NOT NULL, merchant TEXT NOT NULL, amount REAL NOT NULL, category TEXT,
    category_manual INTEGER DEFAULT 0, note TEXT, hash TEXT UNIQUE NOT NULL, imported_at TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE INDEX IF NOT EXISTS idx_tx_date ON transactions(date);
CREATE INDEX IF NOT EXISTS idx_tx_merchant ON transactions(merchant);
CREATE TABLE IF NOT EXISTS rules (id INTEGER PRIMARY KEY, keyword TEXT NOT NULL, category TEXT NOT NULL,
    priority INTEGER DEFAULT 0, UNIQUE(keyword, category));
CREATE TABLE IF NOT EXISTS budgets (category TEXT PRIMARY KEY, monthly_limit REAL NOT NULL);
CREATE TABLE IF NOT EXISTS budget_categories (name TEXT PRIMARY KEY, monthly_limit REAL, position INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS manual_subscriptions (id INTEGER PRIMARY KEY, name TEXT NOT NULL, amount REAL NOT NULL,
    frequency TEXT NOT NULL DEFAULT 'mensuel', next_date TEXT NOT NULL, category TEXT, note TEXT);
CREATE TABLE IF NOT EXISTS salary_confirmations (tx_id INTEGER PRIMARY KEY, confirmed_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS subscription_edits (merchant TEXT PRIMARY KEY, amount REAL, next_date TEXT, frequency TEXT,
    edited_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS subscription_overrides (merchant TEXT PRIMARY KEY, status TEXT NOT NULL);
";

/// Contexte d'une requête : la connexion, la date du jour et le jour de début du mois budgétaire.
pub struct Ctx {
    pub conn: Connection,
    pub aujourdhui: NaiveDate,
    pub maintenant: NaiveDateTime,
    pub jour_cycle: u32,
    pub chemin: PathBuf,
}

/// Une ligne lue dans la base, comme un `dict(row)` Python.
pub type Ligne = Map<String, Value>;

pub fn valeur(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => json!(b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
    }
}

/// Paramètre SQL à partir d'une valeur simple.
pub trait VersSql {
    fn sql(self) -> Sql;
}
impl VersSql for &str {
    fn sql(self) -> Sql {
        Sql::Text(self.to_string())
    }
}
impl VersSql for String {
    fn sql(self) -> Sql {
        Sql::Text(self)
    }
}
impl VersSql for &String {
    fn sql(self) -> Sql {
        Sql::Text(self.clone())
    }
}
impl VersSql for i64 {
    fn sql(self) -> Sql {
        Sql::Integer(self)
    }
}
impl VersSql for f64 {
    fn sql(self) -> Sql {
        Sql::Real(self)
    }
}
pub fn p<T: VersSql>(v: T) -> Sql {
    v.sql()
}
pub fn p_opt_f(v: Option<f64>) -> Sql {
    v.map(Sql::Real).unwrap_or(Sql::Null)
}
pub fn p_opt_i(v: Option<i64>) -> Sql {
    v.map(Sql::Integer).unwrap_or(Sql::Null)
}
pub fn p_opt_s(v: Option<&str>) -> Sql {
    v.map(|s| Sql::Text(s.to_string())).unwrap_or(Sql::Null)
}

impl Ctx {
    pub fn lignes(&self, sql: &str, params: &[Sql]) -> R<Vec<Ligne>> {
        let mut st = self.conn.prepare(sql)?;
        let noms: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
        let mut rows = st.query(params_from_iter(params.iter()))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let mut m = Map::new();
            for (i, n) in noms.iter().enumerate() {
                m.insert(n.clone(), valeur(r.get_ref(i)?));
            }
            out.push(m);
        }
        Ok(out)
    }
    pub fn ligne(&self, sql: &str, params: &[Sql]) -> R<Option<Ligne>> {
        Ok(self.lignes(sql, params)?.into_iter().next())
    }
    /// Première colonne de la première ligne.
    pub fn un(&self, sql: &str, params: &[Sql]) -> R<Value> {
        let mut st = self.conn.prepare(sql)?;
        let mut rows = st.query(params_from_iter(params.iter()))?;
        Ok(match rows.next()? {
            Some(r) => valeur(r.get_ref(0)?),
            None => Value::Null,
        })
    }
    pub fn exec(&self, sql: &str, params: &[Sql]) -> R<usize> {
        Ok(self.conn.execute(sql, params_from_iter(params.iter()))?)
    }
    pub fn insert(&self, sql: &str, params: &[Sql]) -> R<i64> {
        self.conn.execute(sql, params_from_iter(params.iter()))?;
        Ok(self.conn.last_insert_rowid())
    }
    pub fn iso_maintenant(&self) -> String {
        self.maintenant.format("%Y-%m-%dT%H:%M:%S").to_string()
    }
}

// Accès pratiques aux colonnes d'une ligne
pub fn s<'a>(l: &'a Ligne, k: &str) -> Option<&'a str> {
    l.get(k).and_then(|v| v.as_str())
}
pub fn st(l: &Ligne, k: &str) -> String {
    s(l, k).unwrap_or("").to_string()
}
pub fn f(l: &Ligne, k: &str) -> Option<f64> {
    l.get(k).and_then(|v| v.as_f64())
}
pub fn i(l: &Ligne, k: &str) -> Option<i64> {
    l.get(k).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|x| x as i64)))
}

/// Type de compte deviné d'après son nom (`guess_kind`).
pub fn type_compte(nom: &str) -> &'static str {
    const EPARGNE: &[&str] = &["LIVRET", "LDDS", "LEP", "PEL", "CEL", "EPARGNE", "ASSURANCE VIE", "ASSURANCE-VIE", "PEA",
        "TITRE", "COMPTE A TERME", "COMPTE ESPECE"];
    let up = sans_accents(nom).to_uppercase();
    if EPARGNE.iter().any(|w| up.contains(w)) { "epargne" } else { "courant" }
}

fn securiser(chemin: &Path) {
    let dossier = chemin.parent().unwrap_or(Path::new("."));
    let _ = std::fs::create_dir_all(dossier);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dossier, std::fs::Permissions::from_mode(0o700));
        if let Ok(liste) = std::fs::read_dir(dossier) {
            for e in liste.flatten() {
                if e.path().is_file() {
                    let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o600));
                }
            }
        }
    }
}

fn colonnes(conn: &Connection, table: &str) -> R<Vec<String>> {
    let mut st = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let v = st.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// Ouvre la base comme `core.connect()` : tables, migrations, règles par défaut.
pub fn ouvrir(chemin: &Path, aujourdhui: NaiveDate, maintenant: NaiveDateTime) -> R<Ctx> {
    securiser(chemin);
    let conn = Connection::open(chemin)?;
    // Si la synchronisation écrit au même moment, on attend un peu au lieu d'échouer
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")?;
    let avait_salaires: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='salary_confirmations'", [], |_| Ok(()))
        .is_ok();
    conn.execute_batch(DDL_CREDITS)?;
    conn.execute_batch(SCHEMA)?;
    let mut ctx = Ctx { conn, aujourdhui, maintenant, jour_cycle: 1, chemin: chemin.to_path_buf() };
    if !avait_salaires {
        let n = ctx.iso_maintenant();
        ctx.exec("INSERT OR IGNORE INTO salary_confirmations(tx_id, confirmed_at) SELECT id, ? FROM transactions \
                  WHERE category = 'Salaire' AND amount > 0", &[p(n)])?;
    }
    ctx.jour_cycle = crate::reglages::lire(&ctx, "jour_debut_mois")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|d| d.clamp(1, 28) as u32)
        .unwrap_or(1);
    let cols = colonnes(&ctx.conn, "manual_subscriptions")?;
    for (col, typ) in [("payment_day", "INTEGER"), ("keyword", "TEXT"), ("tolerance", "REAL"),
        ("kind", "TEXT DEFAULT 'abonnement'"), ("status", "TEXT DEFAULT 'actif'"), ("cancelled_on", "TEXT"),
        ("sign", "INTEGER DEFAULT -1")] {
        if !cols.iter().any(|c| c == col) {
            ctx.conn.execute_batch(&format!("ALTER TABLE manual_subscriptions ADD COLUMN {col} {typ}"))?;
        }
    }
    if !colonnes(&ctx.conn, "loans")?.iter().any(|c| c == "payment_day") {
        ctx.conn.execute_batch("ALTER TABLE loans RENAME TO loans_old")?;
        ctx.conn.execute_batch(DDL_CREDITS)?;
        ctx.conn.execute_batch("INSERT INTO loans(id, name, total_due, repaid_initial, reference_date, monthly_payment, merchant, note) \
            SELECT id, name, total_due, repaid_initial, reference_date, monthly_payment, merchant, note FROM loans_old; DROP TABLE loans_old;")?;
    }
    let cols = colonnes(&ctx.conn, "accounts")?;
    if !cols.iter().any(|c| c == "balance") {
        ctx.conn.execute_batch("ALTER TABLE accounts ADD COLUMN balance REAL; ALTER TABLE accounts ADD COLUMN balance_at TEXT;")?;
    }
    if !cols.iter().any(|c| c == "kind") {
        ctx.conn.execute_batch("ALTER TABLE accounts ADD COLUMN kind TEXT")?;
    }
    for a in ctx.lignes("SELECT id, name FROM accounts WHERE kind IS NULL", &[])? {
        ctx.exec("UPDATE accounts SET kind = ? WHERE id = ?", &[p(type_compte(&st(&a, "name"))), p(i(&a, "id").unwrap())])?;
    }
    let version: i64 = ctx.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < VERSION_LIBELLES {
        for t in ctx.lignes("SELECT id, label FROM transactions", &[])? {
            ctx.exec("UPDATE transactions SET merchant = ? WHERE id = ?", &[p(marchand(&st(&t, "label"))), p(i(&t, "id").unwrap())])?;
        }
        ctx.conn.execute_batch(&format!("PRAGMA user_version = {VERSION_LIBELLES}"))?;
        crate::budget::reclasser_tout(&ctx)?;
    }
    let n: i64 = ctx.conn.query_row("SELECT COUNT(*) FROM rules", [], |r| r.get(0))?;
    if n == 0 {
        for (cat, mots) in REGLES_PAR_DEFAUT {
            for w in *mots {
                ctx.exec("INSERT OR IGNORE INTO rules(keyword, category) VALUES (?, ?)", &[p(*w), p(*cat)])?;
            }
        }
    }
    Ok(ctx)
}

impl From<rusqlite::Error> for Erreur {
    fn from(e: rusqlite::Error) -> Self {
        Erreur::Technique(e.to_string())
    }
}
