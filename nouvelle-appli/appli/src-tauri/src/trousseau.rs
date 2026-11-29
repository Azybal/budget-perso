//! Identifiants bancaires dans le trousseau du système : Trousseau macOS, Gestionnaire d'identification
//! Windows, Secret Service sous Linux. Une entrée par banque : compte = module Woob, donnée = JSON
//! {module, nom, params}. Ils ne sont lus qu'au moment de la synchro, et jamais écrits ailleurs.
//!
//! Sur Mac, mêmes entrées que l'ancienne appli (« local.budget-perso.banque », et l'entrée Crédit Agricole
//! d'avant le multi-banques) : rien à ressaisir. L'appli d'essai (variable BUDGET_DB) utilise des entrées
//! à part, pour ne jamais toucher aux vraies.

use serde_json::{json, Value};

fn essai() -> bool {
    std::env::var_os("BUDGET_DB").is_some()
}

#[cfg(target_os = "macos")]
mod systeme {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit, SearchResult};
    use security_framework::passwords;

    pub fn service() -> &'static str {
        if super::essai() { "local.budget-perso.banque-essai" } else { "local.budget-perso.banque" }
    }

    /// Entrée Crédit Agricole d'avant le multi-banques (compte = identifiant, donnée = code)
    pub const ANCIEN: &str = "local.budget-perso.credit-agricole";

    /// Le trousseau contient-il l'entrée ? (sans lire le secret : aucune demande d'autorisation)
    pub fn existe(service: &str, compte: Option<&str>) -> bool {
        let mut q = ItemSearchOptions::new();
        q.class(ItemClass::generic_password()).service(service).load_attributes(true).limit(Limit::Max(1));
        if let Some(c) = compte {
            q.account(c);
        }
        q.search().map(|r| !r.is_empty()).unwrap_or(false)
    }

    pub fn lire(compte: &str) -> Option<Vec<u8>> {
        passwords::get_generic_password(service(), compte).ok()
    }

    pub fn ecrire(compte: &str, donnee: &[u8]) -> Result<(), String> {
        passwords::set_generic_password(service(), compte, donnee).map_err(|e| e.to_string())
    }

    pub fn effacer(service: &str, compte: &str) {
        let _ = passwords::delete_generic_password(service, compte);
    }

    /// Identifiant (nom du compte) de l'ancienne entrée Crédit Agricole, s'il y en a une.
    pub fn ancien_compte() -> Option<String> {
        if super::essai() {
            return None;
        }
        let mut q = ItemSearchOptions::new();
        q.class(ItemClass::generic_password()).service(ANCIEN).load_attributes(true).limit(Limit::Max(1));
        let r: Vec<SearchResult> = q.search().ok()?;
        r.into_iter().next()?.simplify_dict()?.get("acct").cloned()
    }

    pub fn ancien_lire(compte: &str) -> Option<Vec<u8>> {
        passwords::get_generic_password(ANCIEN, compte).ok()
    }

    pub fn disponible() -> bool {
        true
    }
}

#[cfg(not(target_os = "macos"))]
mod systeme {
    fn entree(compte: &str) -> Option<keyring::Entry> {
        let service = if super::essai() { "BudgetPerso-essai" } else { "BudgetPerso" };
        keyring::Entry::new(service, compte).ok()
    }

    pub fn existe_module(compte: &str) -> bool {
        entree(compte).map(|e| e.get_secret().is_ok()).unwrap_or(false)
    }

    pub fn lire(compte: &str) -> Option<Vec<u8>> {
        entree(compte)?.get_secret().ok()
    }

    pub fn ecrire(compte: &str, donnee: &[u8]) -> Result<(), String> {
        entree(compte).ok_or("trousseau indisponible")?.set_secret(donnee).map_err(|e| e.to_string())
    }

    pub fn effacer_module(compte: &str) {
        if let Some(e) = entree(compte) {
            let _ = e.delete_credential();
        }
    }

    /// Un trousseau chiffré répond-il ? (sous Linux : GNOME Keyring, KWallet…)
    pub fn disponible() -> bool {
        match entree("_verification").map(|e| e.get_secret()) {
            Some(Ok(_)) | Some(Err(keyring::Error::NoEntry)) => true,
            _ => false,
        }
    }
}

const SITE_CRAGR: &str = "";

/// Le trousseau a-t-il des identifiants pour cette banque ? (sans lire le secret)
pub fn existe(module: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        systeme::existe(systeme::service(), Some(module)) || (module == "cragr" && !essai() && systeme::existe(systeme::ANCIEN, None))
    }
    #[cfg(not(target_os = "macos"))]
    {
        systeme::existe_module(module)
    }
}

/// L'ancienne entrée Crédit Agricole (Mac, avant le multi-banques) existe-t-elle ?
pub fn ancien_cragr() -> bool {
    #[cfg(target_os = "macos")]
    {
        !essai() && systeme::existe(systeme::ANCIEN, None)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Identifiants d'une banque ({module, nom, params}), lus au moment de la synchro.
pub fn lire(module: &str) -> Option<Value> {
    if let Some(octets) = systeme::lire(module) {
        return serde_json::from_slice(&octets).ok();
    }
    #[cfg(target_os = "macos")]
    if module == "cragr" {
        let login = systeme::ancien_compte()?;
        let code = String::from_utf8(systeme::ancien_lire(&login)?).ok()?;
        return Some(json!({"module": "cragr", "nom": "Crédit Agricole",
            "params": {"website": SITE_CRAGR, "login": login, "password": code}}));
    }
    None
}

pub fn ecrire(module: &str, nom: &str, params: &serde_json::Map<String, Value>) -> Result<(), String> {
    let mut donnee = serde_json::to_vec(&json!({"module": module, "nom": nom, "params": params})).map_err(|e| e.to_string())?;
    let r = systeme::ecrire(module, &donnee);
    donnee.iter_mut().for_each(|o| *o = 0);
    r?;
    if module == "cragr" {
        effacer_ancien(); // remplacée par la nouvelle entrée
    }
    Ok(())
}

pub fn effacer(module: &str) {
    #[cfg(target_os = "macos")]
    systeme::effacer(systeme::service(), module);
    #[cfg(not(target_os = "macos"))]
    systeme::effacer_module(module);
    if module == "cragr" {
        effacer_ancien();
    }
}

fn effacer_ancien() {
    #[cfg(target_os = "macos")]
    if let Some(login) = systeme::ancien_compte() {
        systeme::effacer(systeme::ANCIEN, &login);
    }
}

pub fn disponible() -> bool {
    systeme::disponible()
}
