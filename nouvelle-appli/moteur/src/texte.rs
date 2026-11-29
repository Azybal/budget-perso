//! Textes et nombres : mêmes règles que le moteur Python (accents, marchands, arrondis, formats).

use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::UnicodeNormalization;

/// Supprime les accents (décomposition NFKD puis retrait des marques combinantes), comme `strip_accents`.
pub fn sans_accents(s: &str) -> String {
    s.nfkd().filter(|c| canonical_combining_class(*c) == 0).collect()
}

static ESPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Mot-clé normalisé : sans accents, en majuscules, espaces simplifiés (`_kw`).
pub fn kw(s: &str) -> String {
    ESPACES.replace_all(&sans_accents(s).to_uppercase(), " ").trim().to_string()
}

/// Espaces multiples réduits à un seul (`re.sub(r"\s+", " ", s)`).
pub fn espaces_simples(s: &str) -> String {
    ESPACES.replace_all(s, " ").into_owned()
}

/// `str.strip(chars)` de Python.
pub fn strip_chars<'a>(s: &'a str, chars: &str) -> &'a str {
    s.trim_matches(|c| chars.contains(c))
}

static PREFIXES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"^PAIEMENT PAR CARTE( X\d{3,4})?",
        r"^AVOIR CARTE( X\d{3,4})?",
        r"^PAIEMENT CB",
        r"^PAIEMENT",
        r"^CARTE X?\d*",
        r"^CB\*?",
        r"^ACHAT CB",
        r"^FACTURE CARTE",
        r"^VIREMENT EMIS( (WERO|VIR INST|WEB|SEPA))?( VERS)?",
        r"^VIREMENT EN VOTRE FAVEUR( (WERO|VIR INST|SEPA))?( DE)?",
        r"^VIR SEPA RECU",
        r"^VIR SEPA EMIS",
        r"^VIR SEPA",
        r"^VIREMENT SEPA",
        r"^VIREMENT",
        r"^VIR INST",
        r"^VIR",
        r"^PRLV SEPA",
        r"^PRELEVEMENT SEPA",
        r"^PRELEVEMENT",
        r"^PRLV",
        r"^DU \d{2}\d{2}\d{2,4}",
        r"^(MONSIEUR|MADAME|MADEMOISELLE|MLLE|MLE|MME|MR|M\.)\b",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect()
});
static COUPURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(| - | PRELEVEMENT | VOTRE RUM| ICS ?:").unwrap());
static DATES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{1,2}[/.]\d{1,2}([/.]\d{2,4})?\b").unwrap());
static CARTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bX{1,}\d{3,}\b").unwrap());
static REFS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]*\d[A-Z0-9/]{5,}\b").unwrap());
static NOMBRES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d+\b").unwrap());
static AUTRES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Z&+'. ]").unwrap());

/// Nom de marchand stable à partir d'un libellé bancaire (`normalize_merchant`).
pub fn marchand(libelle: &str) -> String {
    let base = sans_accents(libelle).to_uppercase();
    let mut s = espaces_simples(&base).trim().to_string();
    if let Some(m) = COUPURE.find(&s) {
        s = s[..m.start()].to_string();
    }
    for _ in 0..3 {
        for p in PREFIXES.iter() {
            s = strip_chars(&p.replace(&s, ""), " :-*/").to_string();
        }
    }
    s = DATES.replace_all(&s, " ").into_owned();
    s = CARTE.replace_all(&s, " ").into_owned();
    s = REFS.replace_all(&s, " ").into_owned();
    s = NOMBRES.replace_all(&s, " ").into_owned();
    s = AUTRES.replace_all(&s, " ").into_owned();
    let mut mots: Vec<&str> = Vec::new();
    for w in s.split_whitespace() {
        let w = strip_chars(w, ".'");
        if !w.is_empty() && !mots.contains(&w) {
            mots.push(w);
        }
    }
    if mots.is_empty() {
        base.chars().take(30).collect()
    } else {
        mots.iter().take(3).cloned().collect::<Vec<_>>().join(" ")
    }
}

/// `str.title()` de Python : majuscule au début de chaque suite de lettres.
pub fn titre(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prec_lettre = false;
    for c in s.chars() {
        if c.is_uppercase() || c.is_lowercase() {
            if prec_lettre {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prec_lettre = true;
        } else {
            out.push(c);
            prec_lettre = false;
        }
    }
    out
}

/// `round(x, n)` de Python (arrondi correct, au pair en cas d'égalité exacte).
pub fn arrondi(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{:.*}", n, x).parse().unwrap_or(x)
}

pub fn r2(x: f64) -> f64 {
    arrondi(x, 2)
}

pub fn r1(x: f64) -> f64 {
    arrondi(x, 1)
}

/// `round(x)` de Python, vers un entier (au pair en cas d'égalité exacte).
pub fn arrondi_entier(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    if d > 0.5 || (d == 0.5 && (f as i64) % 2 != 0) {
        f as i64 + 1
    } else {
        f as i64
    }
}

/// `repr(float)` de Python : « 900.0 », « 150.5 ».
pub fn repr_float(x: f64) -> String {
    if x.is_finite() && x.fract() == 0.0 && x.abs() < 1e16 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

/// `float(s)` de Python (espaces autour acceptés, « 1_000 » aussi).
pub fn float_py(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t.starts_with('_') || t.ends_with('_') || t.contains("__") {
        return None;
    }
    let t = t.replace('_', "");
    let l = t.to_ascii_lowercase();
    match l.trim_start_matches(['+', '-']) {
        "inf" | "infinity" => {
            return Some(if l.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY });
        }
        "nan" => return Some(f64::NAN),
        _ => {}
    }
    if !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) {
        return None;
    }
    t.parse().ok()
}

/// `int(s)` de Python pour une chaîne (entier strict, espaces autour acceptés).
pub fn int_py(s: &str) -> Option<i64> {
    let t = s.trim().replace('_', "");
    t.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrondis_comme_python() {
        assert_eq!(arrondi(0.125, 2), 0.12);
        assert_eq!(arrondi(2.675, 2), 2.67);
        assert_eq!(arrondi(1.005, 2), 1.0);
        assert_eq!(arrondi(-0.5, 0), -0.0);
        assert_eq!(arrondi_entier(30.5), 30);
        assert_eq!(arrondi_entier(91.5), 92);
        assert_eq!(arrondi_entier(2.5), 2);
        assert_eq!(repr_float(900.0), "900.0");
        assert_eq!(repr_float(150.5), "150.5");
    }

    #[test]
    fn marchands() {
        assert_eq!(marchand("PAIEMENT PAR CARTE X1234 UBER * EATS PENDING 28/10"), "UBER EATS PENDING");
        assert_eq!(marchand("PRLV SEPA NETFLIX.COM"), "NETFLIX.COM");
        assert_eq!(marchand("Virement émis VIR INST vers Sam Dupont"), "SAM DUPONT");
        assert_eq!(titre("UBER EATS"), "Uber Eats");
        assert_eq!(titre("MCDONALD'S 2B"), "Mcdonald'S 2B");
    }
}
