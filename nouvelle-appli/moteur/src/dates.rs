//! Dates et mois budgétaires (un mois peut aller du 25 au 24, salaire versé en avance compris).

use crate::base::p;
use crate::{Erreur, R};
use chrono::{Datelike, Duration, NaiveDate};
use rusqlite::types::Value as Sql;

/// Un salaire versé jusqu'à 5 jours avant le début du mois appartient à ce mois.
pub const AVANCE_SALAIRE: i64 = 5;

pub fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// `date.fromisoformat` (format AAAA-MM-JJ).
pub fn date_iso(s: &str) -> R<NaiveDate> {
    if s.len() == 10
        && let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
            return Ok(d);
        }
    Err(Erreur::Technique(format!("Invalid isoformat string: '{s}'")))
}

pub fn date_debut(s: &str) -> R<NaiveDate> {
    date_iso(s.get(..10).unwrap_or(s))
}

pub fn jours(n: i64) -> Duration {
    Duration::days(n)
}

pub fn dernier_jour(annee: i32, mois: u32) -> u32 {
    let (a, m) = if mois == 12 { (annee + 1, 1) } else { (annee, mois + 1) };
    (NaiveDate::from_ymd_opt(a, m, 1).unwrap() - Duration::days(1)).day()
}

/// Mois budgétaire d'une date, noté AAAA-MM du mois où il se termine (`cycle_of`).
pub fn cycle(jour_cycle: u32, d: NaiveDate) -> String {
    if jour_cycle > 1 && d.day() >= jour_cycle {
        let (a, m) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
        format!("{a:04}-{m:02}")
    } else {
        format!("{:04}-{:02}", d.year(), d.month())
    }
}

/// Mois budgétaire d'une opération : un salaire versé en avance compte dans le mois suivant (`cycle_of_tx`).
pub fn cycle_operation(jour_cycle: u32, d: NaiveDate, categorie: Option<&str>, montant: f64) -> String {
    let d = if jour_cycle > 1 && categorie == Some("Salaire") && montant > 0.0 { d + jours(AVANCE_SALAIRE) } else { d };
    cycle(jour_cycle, d)
}

/// Début (inclus) et fin (exclue) d'un mois budgétaire (`_month_bounds`).
pub fn bornes(jour_cycle: u32, mois: &str) -> R<(String, String)> {
    let parts: Vec<&str> = mois.split('-').collect();
    let erreur = || Erreur::Technique(format!("invalid literal for int() with base 10: '{mois}'"));
    if parts.len() != 2 {
        return Err(Erreur::Technique(format!("too many values to unpack: '{mois}'")));
    }
    let a: i32 = parts[0].trim().parse().map_err(|_| erreur())?;
    let m: u32 = parts[1].trim().parse().map_err(|_| erreur())?;
    let date = |a: i32, m: u32, j: u32| NaiveDate::from_ymd_opt(a, m, j).ok_or_else(|| Erreur::Technique("month must be in 1..12".into()));
    let (debut, fin) = if jour_cycle <= 1 {
        let (fa, fm) = if m == 12 { (a + 1, 1) } else { (a, m + 1) };
        (date(a, m, 1)?, date(fa, fm, 1)?)
    } else {
        let (pa, pm) = if m == 1 { (a - 1, 12) } else { (a, m - 1) };
        (date(pa, pm, jour_cycle)?, date(a, m, jour_cycle)?)
    };
    Ok((iso(debut), iso(fin)))
}

/// Filtre SQL d'une période, en déplaçant les salaires versés en avance vers le mois suivant (`_cycle_clause`).
pub fn clause(jour_cycle: u32, debut: Option<&str>, fin: Option<&str>) -> R<(String, Vec<Sql>)> {
    let debut = debut.filter(|s| !s.is_empty());
    let fin = fin.filter(|s| !s.is_empty());
    if jour_cycle <= 1 || debut.is_none() || fin.is_none() {
        let mut q = String::new();
        let mut v = Vec::new();
        if let Some(d) = debut {
            q += " AND date >= ?";
            v.push(p(d));
        }
        if let Some(f) = fin {
            q += " AND date < ?";
            v.push(p(f));
        }
        return Ok((q, v));
    }
    let (d, f) = (debut.unwrap(), fin.unwrap());
    let d_tot = iso(date_iso(d)? - jours(AVANCE_SALAIRE));
    let f_tot = iso(date_iso(f)? - jours(AVANCE_SALAIRE));
    let q = " AND ((date >= ? AND date < ? AND NOT (category = 'Salaire' AND amount > 0 AND date >= ?)) \
             OR (category = 'Salaire' AND amount > 0 AND date >= ? AND date < ?))";
    Ok((q.to_string(), vec![p(d), p(f), p(f_tot), p(d_tot), p(d)]))
}

/// Date décalée de n périodes, même jour du mois pour mensuel / trimestriel / annuel (`add_period`).
pub fn ajouter_periode(d: NaiveDate, frequence: &str, n: i64) -> NaiveDate {
    match frequence {
        "hebdomadaire" => d + jours(7 * n),
        "4 semaines" => d + jours(28 * n),
        _ => {
            let mois = match frequence {
                "trimestriel" => 3,
                "annuel" => 12,
                _ => 1,
            } * n;
            let total = d.month0() as i64 + mois;
            let a = d.year() as i64 + total.div_euclid(12);
            let m = total.rem_euclid(12) as u32 + 1;
            let a = a as i32;
            NaiveDate::from_ymd_opt(a, m, d.day().min(dernier_jour(a, m))).unwrap()
        }
    }
}

/// Prochaine date (aujourd'hui inclus) tombant le « jour » du mois (`_next_due`).
pub fn prochaine_echeance(jour: i64, aujourdhui: NaiveDate) -> NaiveDate {
    let a_la = |a: i32, m: u32| NaiveDate::from_ymd_opt(a, m, (jour.max(1) as u32).min(dernier_jour(a, m))).unwrap();
    let d = a_la(aujourdhui.year(), aujourdhui.month());
    if d < aujourdhui {
        let (a, m) = if aujourdhui.month() == 12 { (aujourdhui.year() + 1, 1) } else { (aujourdhui.year(), aujourdhui.month() + 1) };
        a_la(a, m)
    } else {
        d
    }
}

/// Médiane (`statistics.median`).
pub fn mediane(v: &[f64]) -> f64 {
    let mut t = v.to_vec();
    t.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = t.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 { t[n / 2] } else { (t[n / 2 - 1] + t[n / 2]) / 2.0 }
}
