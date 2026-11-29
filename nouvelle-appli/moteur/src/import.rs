//! Import de relevés (CSV de n'importe quelle banque, OFX) et ajout des opérations sans doublons.

use crate::base::{i, p, Ctx};
use crate::budget::{classer, regles};
use crate::dates::iso;
use crate::texte::{marchand, r2};
use crate::{Erreur, R};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

pub struct Brute {
    pub date: NaiveDate,
    pub libelle: String,
    pub montant: f64,
}

/// `decode_bytes` : UTF-8 (avec ou sans BOM), sinon Windows-1252.
pub fn decoder(octets: &[u8]) -> String {
    let sans_bom = octets.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(octets);
    match std::str::from_utf8(sans_bom) {
        Ok(t) => t.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(octets).0.into_owned(),
    }
}

/// Montant écrit à la française ou à l'anglaise (`parse_amount`).
pub fn montant(s: &str) -> Option<f64> {
    let mut t: String = s.trim().chars().filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}')).collect();
    t = t.replace('€', "").replace("EUR", "").replace('+', "");
    if t.is_empty() {
        return None;
    }
    let neg = t.starts_with('-') || (t.starts_with('(') && t.ends_with(')'));
    let mut t = t.trim_matches(|c| matches!(c, '-' | '(' | ')')).to_string();
    if t.contains(',') && t.contains('.') {
        if t.rfind(',') > t.rfind('.') {
            t = t.replace('.', "").replace(',', ".");
        } else {
            t = t.replace(',', "");
        }
    } else if t.contains(',') {
        t = t.replace(',', ".");
    }
    let v = crate::texte::float_py(&t)?;
    Some(if neg { -v } else { v })
}

fn nombre(s: &str, min: usize, max: usize) -> Option<u32> {
    if s.len() < min || s.len() > max || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `datetime.strptime` pour les formats de date des relevés.
fn date_format(tete: &str, fmt: &str) -> Option<NaiveDate> {
    let (sep, ordre) = match fmt {
        "%d/%m/%Y" => ('/', "dmY"),
        "%d/%m/%y" => ('/', "dmy"),
        "%Y-%m-%d" => ('-', "Ymd"),
        "%d-%m-%Y" => ('-', "dmY"),
        "%d.%m.%Y" => ('.', "dmY"),
        "%Y/%m/%d" => ('/', "Ymd"),
        "%d-%m-%y" => ('-', "dmy"),
        _ => return None,
    };
    let parts: Vec<&str> = tete.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let (mut a, mut m, mut j) = (0i32, 0u32, 0u32);
    for (c, x) in ordre.chars().zip(parts.iter()) {
        match c {
            'd' => j = nombre(x, 1, 2)?,
            'm' => m = nombre(x, 1, 2)?,
            'Y' => a = nombre(x, 4, 4)? as i32,
            'y' => {
                let v = nombre(x, 2, 2)? as i32;
                a = if v < 69 { 2000 + v } else { 1900 + v };
            }
            _ => {}
        }
    }
    NaiveDate::from_ymd_opt(a, m, j)
}

static OFX_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})(\d{2})(\d{2})").unwrap());

/// Date d'une ligne de relevé (`parse_date`).
pub fn date_releve(s: &str) -> Option<NaiveDate> {
    let s = s.trim();
    let tete = s.split(' ').next().unwrap_or("").split('T').next().unwrap_or("");
    for fmt in ["%d/%m/%Y", "%d/%m/%y", "%Y-%m-%d", "%d-%m-%Y", "%d.%m.%Y", "%Y/%m/%d", "%d-%m-%y"] {
        if let Some(d) = date_format(tete, fmt) {
            return Some(d);
        }
    }
    let c = OFX_DATE.captures(s)?;
    NaiveDate::from_ymd_opt(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)
}

fn entete(h: &str) -> String {
    let mut h = h.trim().to_lowercase();
    for (a, b) in [("é", "e"), ("è", "e"), ("ê", "e"), ("à", "a"), ("ô", "o"), ("û", "u")] {
        h = h.replace(a, b);
    }
    h
}

fn colonne(entetes: &[String], candidats: &[&str], exclus: &[&str]) -> Option<usize> {
    entetes.iter().position(|h| candidats.iter().any(|c| h.contains(c)) && !exclus.iter().any(|e| h.contains(e)))
}

fn lignes_texte(t: &str) -> Vec<&str> {
    let mut v: Vec<&str> = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if t.ends_with('\n') {
        v.pop();
    }
    v.into_iter().flat_map(|l| l.split('\r')).collect()
}

/// Lecteur CSV (guillemets doublés, séparateurs et retours à la ligne dans les guillemets).
fn lire_csv(texte: &str, sep: char) -> Vec<Vec<String>> {
    let mut lignes = Vec::new();
    let mut ligne: Vec<String> = Vec::new();
    let mut champ = String::new();
    let (mut guillemets, mut debut_champ, mut a_du_contenu) = (false, true, false);
    let mut it = texte.chars().peekable();
    while let Some(c) = it.next() {
        if guillemets {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    champ.push('"');
                    it.next();
                } else {
                    guillemets = false;
                }
            } else {
                champ.push(c);
            }
            continue;
        }
        match c {
            '"' if debut_champ => {
                guillemets = true;
                debut_champ = false;
                a_du_contenu = true;
            }
            c if c == sep => {
                ligne.push(std::mem::take(&mut champ));
                debut_champ = true;
                a_du_contenu = true;
            }
            '\r' | '\n' => {
                if c == '\r' && it.peek() == Some(&'\n') {
                    it.next();
                }
                if a_du_contenu || !champ.is_empty() {
                    ligne.push(std::mem::take(&mut champ));
                }
                lignes.push(std::mem::take(&mut ligne));
                debut_champ = true;
                a_du_contenu = false;
            }
            _ => {
                champ.push(c);
                debut_champ = false;
                a_du_contenu = true;
            }
        }
    }
    if a_du_contenu || !champ.is_empty() || !ligne.is_empty() {
        ligne.push(champ);
        lignes.push(ligne);
    }
    lignes
}

static GUILLEMETS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r#"(?s)(?P<delim>[^\w\n"'])(?P<space> ?)(?P<quote>["']).*?(?P<fin>["'])(?P<delim2>[^\w\n"'])"#,
        r#"(?sm)(?:^|\n)(?P<quote>["']).*?(?P<fin>["'])(?P<delim>[^\w\n"'])(?P<space> ?)"#,
        r#"(?sm)(?P<delim>[^\w\n"'])(?P<space> ?)(?P<quote>["']).*?(?P<fin>["'])(?:$|\n)"#,
    ]
    .iter()
    .map(|x| Regex::new(x).unwrap())
    .collect()
});

/// Séparateur des colonnes (`csv.Sniffer`, simplifié : guillemets d'abord, puis régularité par ligne).
fn separateur(echantillon: &str) -> char {
    const PERMIS: &[char] = &[';', ',', '\t', '|'];
    for re in GUILLEMETS.iter() {
        let mut comptes: HashMap<char, usize> = HashMap::new();
        let mut trouve = false;
        for c in re.captures_iter(echantillon) {
            if c["quote"] != c["fin"] {
                continue;
            }
            if let Some(d2) = c.name("delim2")
                && d2.as_str() != &c["delim"] {
                    continue;
                }
            trouve = true;
            if let Some(d) = c.name("delim").and_then(|d| d.as_str().chars().next())
                && PERMIS.contains(&d) {
                    *comptes.entry(d).or_default() += 1;
                }
        }
        if trouve {
            if let Some((d, _)) = PERMIS.iter().filter_map(|d| comptes.get(d).map(|n| (*d, *n))).max_by_key(|x| x.1) {
                return d;
            }
            break;
        }
    }
    let lignes: Vec<&str> = echantillon.lines().filter(|l| !l.is_empty()).collect();
    let mut retenus = Vec::new();
    for d in PERMIS {
        let n: Vec<usize> = lignes.iter().map(|l| l.matches(*d).count()).collect();
        let mut freq: HashMap<usize, usize> = HashMap::new();
        for x in &n {
            *freq.entry(*x).or_default() += 1;
        }
        if let Some((mode, combien)) = freq.into_iter().max_by_key(|x| (x.1, x.0))
            && mode > 0 && !n.is_empty() && combien as f64 / n.len() as f64 >= 0.9 {
                retenus.push(*d);
            }
    }
    for d in [',', '\t', ';', '|'] {
        if retenus.contains(&d) {
            return d;
        }
    }
    if echantillon.matches(';').count() > echantillon.matches(',').count() { ';' } else { ',' }
}

/// Opérations d'un relevé CSV (`parse_csv`).
pub fn lire_releve_csv(texte: &str) -> R<Vec<Brute>> {
    let lignes = lignes_texte(texte);
    let mut debut = 0;
    for (n, l) in lignes.iter().take(30).enumerate() {
        let e = entete(l);
        if e.contains("date") && ["montant", "amount", "debit", "credit", "libelle", "label", "description"].iter().any(|k| e.contains(k)) {
            debut = n;
            break;
        }
    }
    let corps = lignes[debut.min(lignes.len())..].join("\n");
    let echantillon: String = corps.chars().take(4000).collect();
    let sep = separateur(&echantillon);
    let rangs = lire_csv(&corps, sep);
    if rangs.is_empty() {
        return Ok(vec![]);
    }
    let entetes: Vec<String> = rangs[0].iter().map(|h| entete(h)).collect();
    let c_date = colonne(&entetes, &["date operation", "date op", "date de l'operation", "date"], &["valeur"])
        .filter(|&x| x != 0)
        .or_else(|| colonne(&entetes, &["date"], &[]));
    let c_lib = colonne(&entetes, &["libelle", "label", "description", "intitule", "nature", "detail", "beneficiaire", "payee", "memo"], &[]);
    let c_mt = colonne(&entetes, &["montant", "amount", "somme", "valeur (eur)"], &["date"]);
    let c_deb = colonne(&entetes, &["debit"], &[]);
    let c_cre = colonne(&entetes, &["credit"], &[]);
    let (Some(c_date), Some(c_lib)) = (c_date, c_lib) else {
        return Err(Erreur::msg(format!("Colonnes non reconnues. En-têtes trouvés : {}. Il faut au moins une date, un libellé et un montant (ou débit/crédit).", rangs[0].join(", "))));
    };
    if c_mt.is_none() && c_deb.is_none() && c_cre.is_none() {
        return Err(Erreur::msg(format!("Colonnes non reconnues. En-têtes trouvés : {}. Il faut au moins une date, un libellé et un montant (ou débit/crédit).", rangs[0].join(", "))));
    }
    let extra = colonne(&entetes, &["detail", "complement", "libelle operation"], &[]);
    let mut out = Vec::new();
    for r in &rangs[1..] {
        if r.len() <= c_date.max(c_lib) {
            continue;
        }
        let Some(d) = date_releve(&r[c_date]) else { continue };
        let mut lib = r[c_lib].trim().to_string();
        if let Some(e) = extra
            && e != c_lib && e < r.len() && !r[e].trim().is_empty() {
                lib = format!("{} {}", lib, r[e].trim()).trim().to_string();
            }
        let mut mt = c_mt.filter(|c| *c < r.len()).and_then(|c| montant(&r[c]));
        if mt.is_none() {
            let deb = c_deb.filter(|c| *c < r.len()).and_then(|c| montant(&r[c]));
            let cre = c_cre.filter(|c| *c < r.len()).and_then(|c| montant(&r[c]));
            if let Some(x) = deb.filter(|x| *x != 0.0) {
                mt = Some(-x.abs());
            } else if let Some(x) = cre.filter(|x| *x != 0.0) {
                mt = Some(x.abs());
            }
        }
        let Some(mt) = mt else { continue };
        if lib.is_empty() {
            continue;
        }
        out.push(Brute { date: d, libelle: lib, montant: r2(mt) });
    }
    Ok(out)
}

/// Opérations d'un relevé OFX (`parse_ofx`).
pub fn lire_releve_ofx(texte: &str) -> Vec<Brute> {
    let haut = texte.to_uppercase();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = haut[pos..].find("<STMTTRN>") {
        let debut = pos + i + "<STMTTRN>".len();
        let fins = ["</STMTTRN>", "<STMTTRN>", "</BANKTRANLIST>"].iter().filter_map(|m| haut[debut..].find(m)).min();
        let Some(longueur) = fins else { break };
        let bloc = &texte[debut..debut + longueur];
        pos = debut + longueur;
        let tag = |nom: &str| -> String {
            let re = Regex::new(&format!(r"(?i)<{nom}>([^<\r\n]*)")).unwrap();
            re.captures(bloc).map(|c| c[1].trim().to_string()).unwrap_or_default()
        };
        let d = date_releve(&tag("DTPOSTED"));
        let mt = montant(&tag("TRNAMT").replace(',', "."));
        let lib = [tag("NAME"), tag("MEMO")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ").trim().to_string();
        if let (Some(d), Some(mt)) = (d, mt)
            && !lib.is_empty() {
                out.push(Brute { date: d, libelle: lib, montant: r2(mt) });
            }
    }
    out
}

pub fn lire_releve(nom: &str, octets: &[u8]) -> R<Vec<Brute>> {
    let texte = decoder(octets);
    let n = nom.to_lowercase();
    let debut: String = texte.to_uppercase().chars().take(2000).collect();
    if n.ends_with(".ofx") || n.ends_with(".qfx") || debut.contains("<OFX>") {
        return Ok(lire_releve_ofx(&texte));
    }
    lire_releve_csv(&texte)
}

/// Compte existant ou créé (`get_or_create_account`).
pub fn compte(ctx: &Ctx, nom: Option<&str>, source: &str) -> R<i64> {
    let nom = nom.map(str::trim).filter(|x| !x.is_empty()).unwrap_or("Compte principal");
    if let Some(r) = ctx.ligne("SELECT id FROM accounts WHERE name = ?", &[p(nom)])? {
        return Ok(i(&r, "id").unwrap());
    }
    ctx.insert("INSERT INTO accounts(name, source) VALUES (?, ?)", &[p(nom), p(source)])
}

/// Ajoute des opérations sans doublons (même empreinte que le moteur Python).
pub fn ajouter_operations(ctx: &Ctx, nom_compte: &str, ops: &[Brute], source: &str) -> R<Value> {
    let id = compte(ctx, Some(nom_compte), source)?;
    let r = regles(ctx)?;
    let mut vus: HashMap<String, usize> = HashMap::new();
    let (mut ajoutees, mut doublons) = (0, 0);
    for t in ops {
        let base = format!("{}|{}|{:.2}|{}", id, iso(t.date), t.montant, t.libelle.to_uppercase().trim());
        let n = vus.entry(base.clone()).or_insert(0);
        let empreinte = sha1_smol::Sha1::from(format!("{base}|{n}")).digest().to_string();
        *n += 1;
        let cat = classer(&r, &t.libelle, t.montant);
        let res = ctx.conn.execute("INSERT INTO transactions(account_id, date, label, merchant, amount, category, hash) VALUES (?, ?, ?, ?, ?, ?, ?)",
            rusqlite::params![id, iso(t.date), t.libelle, marchand(&t.libelle), t.montant, cat, empreinte]);
        match res {
            Ok(_) => ajoutees += 1,
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => doublons += 1,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(json!({"ajoutees": ajoutees, "doublons_ignores": doublons, "compte": nom_compte}))
}

pub fn importer(ctx: &Ctx, nom_fichier: &str, octets: &[u8], compte: Option<&str>) -> R<Value> {
    let ops = lire_releve(nom_fichier, octets)?;
    if ops.is_empty() {
        return Err(Erreur::msg("Aucune opération trouvée dans ce fichier."));
    }
    let nom = compte.filter(|x| !x.is_empty()).unwrap_or("Compte principal");
    let mut res = ajouter_operations(ctx, nom, &ops, "import")?;
    let min = ops.iter().map(|t| t.date).min().unwrap();
    let max = ops.iter().map(|t| t.date).max().unwrap();
    res["periode"] = json!([iso(min), iso(max)]);
    Ok(res)
}
