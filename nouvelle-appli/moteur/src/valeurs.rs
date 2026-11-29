//! Valeurs reçues de la page (JSON) interprétées comme le faisait Python : `str()`, `float()`, `int()`, vrai / faux.

use crate::texte::{float_py, int_py, repr_float};
use crate::{Erreur, R};
use serde_json::Value;

/// `str(valeur)` de Python.
pub fn str_py(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                repr_float(n.as_f64().unwrap_or(0.0))
            }
        }
        autre => autre.to_string(),
    }
}

/// Valeur « vraie » au sens de Python (`if valeur:`).
pub fn vrai(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Vide au sens de `valeur in (None, "")`.
pub fn vide(v: &Value) -> bool {
    v.is_null() || v.as_str() == Some("")
}

/// `float(valeur)` de Python.
pub fn float_de(v: &Value) -> R<f64> {
    match v {
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => float_py(s).ok_or_else(|| Erreur::Technique(format!("could not convert string to float: '{s}'"))),
        _ => Err(Erreur::Technique("float() argument must be a string or a real number, not 'NoneType'".into())),
    }
}

/// `int(valeur)` de Python.
pub fn int_de(v: &Value) -> R<i64> {
    match v {
        Value::Number(n) => Ok(n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0).trunc() as i64)),
        Value::Bool(b) => Ok(*b as i64),
        Value::String(s) => int_py(s).ok_or_else(|| Erreur::Technique(format!("invalid literal for int() with base 10: '{s}'"))),
        _ => Err(Erreur::Technique("int() argument must be a string, a bytes-like object or a real number, not 'NoneType'".into())),
    }
}

/// Texte d'un champ du corps (None si absent ou nul).
pub fn texte(v: &Value) -> Option<String> {
    if v.is_null() { None } else { Some(str_py(v)) }
}
