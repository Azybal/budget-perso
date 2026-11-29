//! Copie la page de l'appli et la liste des banques à chaque compilation :
//! - version publique (fabriquée sur GitHub) : dossier « page » des sources, préparé sans données personnelles ;
//! - sinon (Mac de l'auteur) : budget/static/index.html et budget/banques.json, la même interface que l'appli d'origine.
use std::path::Path;

fn main() {
    let ici = Path::new(env!("CARGO_MANIFEST_DIR"));
    let publique = ici.join("../../page");
    let fichiers = if publique.join("index.html").is_file() {
        [(publique.join("index.html"), "index.html"), (publique.join("banques.json"), "banques.json")]
    } else {
        let racine = ici.join("../../..");
        [(racine.join("budget/static/index.html"), "index.html"), (racine.join("budget/banques.json"), "banques.json")]
    };
    let sortie = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed={}", publique.display());
    for (p, nom) in &fichiers {
        println!("cargo:rerun-if-changed={}", p.display());
        std::fs::copy(p, Path::new(&sortie).join(nom)).unwrap_or_else(|e| panic!("{} : {e}", p.display()));
    }
    tauri_build::build()
}
