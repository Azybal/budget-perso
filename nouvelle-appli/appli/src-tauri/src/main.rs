//! Budget perso — l'appli (Tauri + moteur Rust).
//!
//! - La page (budget/static/index.html, copiée à la compilation) et le moteur sont servis par un canal interne
//!   « budget:// » : aucun port réseau n'est ouvert, rien n'est accessible depuis l'extérieur de l'appli.
//! - Les fonctions natives (enregistrer sous, Touch ID, liens, thème de la fenêtre…) passent par `fonction` et `message`.
//! - Les données restent au même endroit que la version précédente (pas de migration).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod banque;
mod natif;
mod trousseau;

use budget_moteur::Moteur;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use tauri::http::{header, Response, StatusCode};
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, State, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;

const PAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.html"));
const BANQUES: &str = include_str!(concat!(env!("OUT_DIR"), "/banques.json"));
const SITE: &str = "https://azybal.github.io/budget-perso/";
const CODE: &str = "https://github.com/Azybal/budget-perso";

#[cfg(target_os = "macos")]
const PLATEFORME: &str = "macos";
#[cfg(target_os = "windows")]
const PLATEFORME: &str = "windows";
#[cfg(target_os = "linux")]
const PLATEFORME: &str = "linux";

/// Préférences propres à l'appareil (comme les UserDefaults de l'ancienne appli Mac).
#[derive(Clone)]
struct Prefs {
    verrou: bool,
    verrou_apres: String,
    synchro_auto: String,
}

struct Etat {
    moteur: Moteur,
    donnees: PathBuf,
    prefs: Mutex<Prefs>,
    fichier_prefs: PathBuf,
    sortie_premier_plan: Mutex<Option<Instant>>,
    zoom: Mutex<f64>,
    /// Module bancaire caché (absent : synchro impossible)
    module_banque: Option<banque::ModuleBanque>,
    synchro_en_cours: AtomicBool,
    /// Tuyau vers le module en cours (codes de vérification)
    entree_synchro: Mutex<Option<std::process::ChildStdin>>,
    synchro_auto_faite: AtomicBool,
    /// Mise à jour téléchargée, installée au redémarrage (Windows : l'installateur ferme l'appli)
    mise_a_jour: Mutex<Option<(tauri_plugin_updater::Update, Vec<u8>)>>,
}

impl Etat {
    fn enregistrer_prefs(&self) {
        let p = self.prefs.lock().unwrap().clone();
        let v = json!({"verrou": p.verrou, "verrou_apres": p.verrou_apres, "synchro_auto": p.synchro_auto});
        let _ = std::fs::write(&self.fichier_prefs, serde_json::to_vec_pretty(&v).unwrap());
    }
}

/// Dossier des données : le même que la version précédente du logiciel, ou celui indiqué dans
/// « emplacement.json » ({"donnees": "…"}, dossier de configuration de l'appli) : ex. les données
/// de l'ancienne appli Mac, partagées avec d'autres outils de l'auteur.
fn dossier_donnees(config: &std::path::Path) -> PathBuf {
    if let Ok(db) = std::env::var("BUDGET_DB") {
        return PathBuf::from(db).parent().map(PathBuf::from).unwrap_or_default();
    }
    let choisi = std::fs::read(config.join("emplacement.json")).ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["donnees"].as_str().map(PathBuf::from))
        .filter(|d| d.is_absolute());
    if let Some(d) = choisi {
        return d;
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| home());
        base.join("BudgetPerso").join("donnees")
    }
    #[cfg(target_os = "macos")]
    {
        home().join("Library/Application Support/BudgetPerso/donnees")
    }
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".local/share"));
        base.join("budget-perso").join("donnees")
    }
}

fn home() -> PathBuf {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

fn fenetre(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

/// Exécute du JavaScript dans la page.
fn page(app: &AppHandle, js: &str) {
    if let Some(w) = fenetre(app) {
        let _ = w.eval(js);
    }
}

/// Envoie un évènement à la page (`window.bankEvent`), comme l'ancienne appli.
fn evenement(app: &AppHandle, ev: Value) {
    page(app, &format!("window.bankEvent && window.bankEvent({ev})"));
    let _ = app.emit("budget", ev);
}

/// Banques connectées (noms seulement, aucun secret) : la liste, limitée à celles qui ont des identifiants.
fn banques_connectees(etat: &Etat) -> Vec<Value> {
    let mut liste: Vec<Value> = std::fs::read(etat.donnees.join("banques_connectees.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok())
        .unwrap_or_default();
    if trousseau::ancien_cragr() && !liste.iter().any(|b| b["module"] == "cragr") {
        liste.insert(0, json!({"module": "cragr", "nom": "Crédit Agricole"}));
    }
    liste.retain(|b| b["module"].as_str().is_some_and(trousseau::existe));
    liste
}

fn enregistrer_liste(etat: &Etat, liste: &[Value]) {
    let chemin = etat.donnees.join("banques_connectees.json");
    let _ = std::fs::create_dir_all(&etat.donnees);
    if std::fs::write(&chemin, serde_json::to_vec(liste).unwrap_or_default()).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(0o600));
        }
    }
}

fn oublier_banque(etat: &Etat, module: &str) {
    trousseau::effacer(module);
    let liste: Vec<Value> = banques_connectees(etat).into_iter().filter(|b| b["module"] != module).collect();
    enregistrer_liste(etat, &liste);
}

fn etat_page(etat: &Etat) -> Value {
    json!({"event": "state", "connected": !banques_connectees(etat).is_empty(),
           "syncing": etat.synchro_en_cours.load(Ordering::SeqCst)})
}

/// Vérifie les champs saisis (banques.json) et range les identifiants dans le trousseau.
fn connecter_banque(etat: &Etat, module: &str, valeurs: &Value) -> Result<(), String> {
    let catalogue: Vec<Value> = serde_json::from_str(BANQUES).unwrap_or_default();
    let b = catalogue.iter().find(|b| b["module"] == module).ok_or("Choisis ta banque.")?;
    let nom = b["nom"].as_str().unwrap_or(module);
    let mut params = serde_json::Map::new();
    for c in b["champs"].as_array().into_iter().flatten() {
        let Some(id) = c["id"].as_str() else { continue };
        let libelle = c["label"].as_str().unwrap_or(id);
        let v = if c["type"] == "bool" {
            let oui = match &valeurs[id] {
                Value::Bool(x) => *x,
                Value::String(x) => ["true", "1", "on", "True"].contains(&x.as_str()),
                _ => false,
            };
            (if oui { "true" } else { "false" }).to_string()
        } else {
            let v = valeurs[id].as_str().or(c["default"].as_str()).unwrap_or("").trim().to_string();
            if v.is_empty() {
                return Err(format!("Remplis « {libelle} »."));
            }
            if let Some(rx) = c["regexp"].as_str() {
                let motif = format!("^(?:{})$", rx.trim_start_matches('^').trim_end_matches('$'));
                if regex::Regex::new(&motif).is_ok_and(|r| !r.is_match(&v)) {
                    return Err(format!("« {libelle} » n'a pas le bon format."));
                }
            }
            v
        };
        params.insert(id.to_string(), json!(v));
    }
    let r = trousseau::ecrire(module, nom, &params).map_err(|_| "Impossible d'enregistrer les identifiants dans le trousseau.".to_string());
    for v in params.values_mut() {
        *v = Value::Null;
    }
    r?;
    let mut liste: Vec<Value> = banques_connectees(etat).into_iter().filter(|b| b["module"] != module).collect();
    liste.push(json!({"module": module, "nom": nom}));
    enregistrer_liste(etat, &liste);
    Ok(())
}

/// Fenêtre d'alerte (comme l'ancienne appli Mac).
fn alerte(app: &AppHandle, titre: &str, texte: &str) {
    let (titre, texte) = (titre.to_string(), texte.to_string());
    let w = fenetre(app);
    tauri::async_runtime::spawn(async move {
        let mut d = rfd::AsyncMessageDialog::new().set_title(&titre).set_description(&texte).set_level(rfd::MessageLevel::Warning);
        if let Some(w) = &w {
            d = d.set_parent(w);
        }
        d.show().await;
    });
}

/// Lance la synchronisation, une banque après l'autre (toutes, ou seulement celles indiquées).
fn synchroniser(app: &AppHandle, auto: bool, seulement: Option<Vec<String>>) {
    let etat = app.state::<Etat>();
    if etat.synchro_en_cours.load(Ordering::SeqCst) {
        return;
    }
    let banques: Vec<String> = banques_connectees(&etat)
        .iter()
        .filter_map(|b| b["module"].as_str().map(String::from))
        .filter(|m| seulement.as_ref().is_none_or(|s| s.contains(m)))
        .collect();
    if banques.is_empty() {
        if !auto {
            page(app, "window.openBankDialog && window.openBankDialog()");
        }
        return;
    }
    let Some(module) = etat.module_banque.clone() else {
        if !auto {
            alerte(app, "Module bancaire absent", "Le module de connexion bancaire est introuvable dans l'appli. Réinstalle Budget perso.");
        }
        return;
    };
    if etat.synchro_en_cours.swap(true, Ordering::SeqCst) {
        return;
    }
    evenement(app, json!({"event": "status", "message": "Synchronisation…"}));
    let app = app.clone();
    std::thread::spawn(move || {
        let etat = app.state::<Etat>();
        let woob = etat.donnees.join("woob");
        for m in banques {
            let Some(identifiants) = trousseau::lire(&m) else { continue };
            banque::synchroniser(&module, &woob, &etat.moteur, identifiants, &etat.entree_synchro, |mut ev| {
                if ev["event"] == "error" {
                    let message = ev["message"].as_str().unwrap_or("Erreur inconnue").to_string();
                    match ev["kind"].as_str().unwrap_or("") {
                        "identifiants" => {
                            // Identifiants refusés : on les efface pour ne pas réessayer en boucle (blocage par la banque)
                            oublier_banque(&etat, &m);
                            alerte(&app, "Connexion refusée", &format!("{message}\n\nTes identifiants ont été effacés : reconnecte cette banque (Paramètres › Banques)."));
                        }
                        "annule" => {}
                        "indisponible" if auto => {}
                        _ => alerte(&app, "Synchronisation impossible", &message),
                    }
                }
                ev["auto"] = json!(auto);
                evenement(&app, ev);
            });
        }
        etat.synchro_en_cours.store(false, Ordering::SeqCst);
        evenement(&app, json!({"event": "finished"}));
    });
}

/// Petit journal technique (sans données personnelles) des mises à jour, à côté des données.
fn journal_maj(etat: &Etat, msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(etat.donnees.join("mises-a-jour.log")) {
        let _ = writeln!(f, "{}  {msg}", chrono::Local::now().format("%Y-%m-%dT%H:%M:%S"));
    }
}

/// Mises à jour automatiques : 20 s après le lancement, puis toutes les 6 h. Le paquet est vérifié
/// (signature de l'auteur, numéro de version signé) avant d'être installé ; la page propose de redémarrer.
fn mises_a_jour(app: AppHandle) {
    // Jamais dans l'appli d'essai, ni dans l'appli fabriquée par l'auteur sur son Mac (BP_SANS_MAJ)
    if cfg!(debug_assertions) || option_env!("BP_SANS_MAJ").is_some() || std::env::var_os("BUDGET_DB").is_some() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(20));
        loop {
            if tauri::async_runtime::block_on(chercher_mise_a_jour(&app)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(6 * 3600));
        }
    });
}

async fn chercher_mise_a_jour(app: &AppHandle) -> bool {
    use tauri_plugin_updater::UpdaterExt;
    let etat = app.state::<Etat>();
    let updater = match app.updater() {
        Ok(u) => u,
        Err(e) => {
            journal_maj(&etat, &format!("module indisponible : {e}"));
            return false;
        }
    };
    let maj = match updater.check().await {
        Ok(Some(m)) => m,
        Ok(None) => return false,
        Err(e) => {
            journal_maj(&etat, &format!("recherche impossible : {e}"));
            return false;
        }
    };
    let octets = match maj.download(|_, _| {}, || {}).await {
        Ok(o) => o,
        Err(e) => {
            journal_maj(&etat, &format!("version {} refusée ou non téléchargée : {e}", maj.version));
            return false;
        }
    };
    let notes = maj.body.clone().unwrap_or_default().split("———").next().unwrap_or("").trim().to_string();
    let version = maj.version.clone();
    if cfg!(windows) {
        *etat.mise_a_jour.lock().unwrap() = Some((maj, octets));
    } else if let Err(e) = maj.install(&octets) {
        journal_maj(&etat, &format!("version {version} non installée : {e}"));
        return false;
    }
    journal_maj(&etat, &format!("version {version} prête"));
    evenement(app, json!({"event": "update_installed", "version": version, "notes": notes}));
    true
}

/// Windows : lance l'installateur de la mise à jour en attente (il ferme l'appli puis la rouvre).
fn installer_mise_a_jour_en_attente(app: &AppHandle) -> bool {
    let etat = app.state::<Etat>();
    let attente = etat.mise_a_jour.lock().unwrap().take();
    match attente {
        Some((maj, octets)) => match maj.install(&octets) {
            Ok(()) => true,
            Err(e) => {
                journal_maj(&etat, &format!("installation impossible : {e}"));
                false
            }
        },
        None => false,
    }
}

/// Synchro automatique au lancement, selon le réglage : jamais, à chaque ouverture, ou si la dernière date de plus de 6 h.
fn synchro_au_lancement(app: &AppHandle) {
    let etat = app.state::<Etat>();
    if etat.synchro_auto_faite.swap(true, Ordering::SeqCst) {
        return;
    }
    let mode = etat.prefs.lock().unwrap().synchro_auto.clone();
    let vieille = etat.moteur.etat_banque().get("last_sync").and_then(Value::as_str)
        .and_then(|s| chrono::NaiveDateTime::parse_from_str(s.get(..19)?, "%Y-%m-%dT%H:%M:%S").ok())
        .is_none_or(|t| (chrono::Local::now().naive_local() - t).num_seconds() > 6 * 3600);
    if mode != "off" && (mode == "ouverture" || vieille) && !banques_connectees(&etat).is_empty() {
        synchroniser(app, true, None);
    }
}

fn ouvrir_lien(app: &AppHandle, quoi: &str) {
    let url = match quoi {
        "site" => SITE,
        "code" => CODE,
        _ => return,
    };
    let _ = app.opener().open_url(url, None::<&str>);
}

/// Messages simples de la page (`toApp`).
fn traiter_message(app: &AppHandle, etat: &Etat, cmd: &str) {
    #[cfg(debug_assertions)]
    eprintln!("[essai] message reçu de la page : {cmd}");
    match cmd {
        "sync" => synchroniser(app, false, None),
        "connect" => page(app, "window.openBankDialog && window.openBankDialog()"),
        "state" => evenement(app, etat_page(etat)),
        "openData" => {
            let _ = app.opener().open_path(etat.donnees.to_string_lossy(), None::<&str>);
        }
        "theme:clair" | "theme:sombre" | "theme:auto" => {
            if let Some(w) = fenetre(app) {
                let t = match cmd {
                    "theme:clair" => Some(Theme::Light),
                    "theme:sombre" => Some(Theme::Dark),
                    _ => None,
                };
                let _ = w.set_theme(t);
            }
        }
        _ if cmd.starts_with("autosync:") => {
            let v = &cmd["autosync:".len()..];
            if ["off", "6h", "ouverture"].contains(&v) {
                etat.prefs.lock().unwrap().synchro_auto = v.to_string();
                etat.enregistrer_prefs();
            }
        }
        _ if cmd.starts_with("open:") => ouvrir_lien(app, &cmd["open:".len()..]),
        _ => {}
    }
}

#[tauri::command]
fn message(app: AppHandle, etat: State<'_, Etat>, cmd: String) {
    traiter_message(&app, &etat, &cmd);
}

/// Fonctions avec réponse (mêmes noms que l'ancienne appli et la version Python).
#[tauri::command]
async fn fonction(app: AppHandle, etat: State<'_, Etat>, nom: String, args: Vec<Value>) -> Result<Value, String> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    #[cfg(debug_assertions)]
    eprintln!("[essai] fonction appelée par la page : {nom}");
    Ok(match nom.as_str() {
        "banques" => serde_json::from_str::<Value>(BANQUES).map_err(|e| e.to_string())?,
        "status" => json!({"connectees": banques_connectees(&etat), "syncing": etat.synchro_en_cours.load(Ordering::SeqCst),
                           "trousseau_ok": trousseau::disponible(), "systeme": PLATEFORME}),
        "connect" => {
            let module = arg(0).as_str().unwrap_or("").to_string();
            match connecter_banque(&etat, &module, &arg(1)) {
                Ok(()) => {
                    synchroniser(&app, false, Some(vec![module]));
                    json!({"ok": true})
                }
                Err(e) => json!({"ok": false, "erreur": e}),
            }
        }
        "disconnect" => {
            oublier_banque(&etat, arg(0).as_str().unwrap_or(""));
            evenement(&app, etat_page(&etat));
            json!({"ok": true})
        }
        "answer" => json!(banque::repondre(&etat.entree_synchro, &arg(0))),
        "cancel_question" => json!(banque::repondre(&etat.entree_synchro, &json!({"_annuler": true}))),
        "message" => {
            traiter_message(&app, &etat, arg(0).as_str().unwrap_or(""));
            json!(true)
        }
        "unlock" => {
            let (ok, err) = natif::authentifier("déverrouiller tes comptes").await;
            json!({"ok": ok, "erreur": err.unwrap_or_default()})
        }
        "set_lock" => {
            let voulu = arg(0).as_bool().unwrap_or(false);
            let raison = if voulu { "activer le verrouillage de Budget perso" } else { "désactiver le verrouillage de Budget perso" };
            let (ok, err) = natif::authentifier(raison).await;
            if ok {
                etat.prefs.lock().unwrap().verrou = voulu;
                etat.enregistrer_prefs();
            }
            json!({"ok": ok, "erreur": err.unwrap_or_default()})
        }
        "get_prefs" => {
            let p = etat.prefs.lock().unwrap().clone();
            json!({"lock": p.verrou, "lockAfter": p.verrou_apres, "syncAuto": p.synchro_auto, "biometrie": natif::verrou_disponible()})
        }
        "set_pref" => {
            if arg(0).as_str() == Some("lockAfter") {
                if let Some(v) = arg(1).as_str().filter(|v| ["0", "1", "5", "15", "60"].contains(v)) {
                    etat.prefs.lock().unwrap().verrou_apres = v.to_string();
                    etat.enregistrer_prefs();
                }
            }
            json!(true)
        }
        "choose_save_path" => {
            let nom = arg(0).as_str().unwrap_or("Budget perso").to_string();
            let mut d = rfd::AsyncFileDialog::new().set_file_name(&nom);
            if let Some(w) = fenetre(&app) {
                d = d.set_parent(&w);
            }
            match d.save_file().await {
                Some(f) => json!(f.path().to_string_lossy()),
                None => Value::Null,
            }
        }
        "restart" => {
            if !installer_mise_a_jour_en_attente(&app) {
                app.restart();
            }
            json!(true)
        }
        "app_info" => json!({"version": app.package_info().version.to_string(), "systeme": PLATEFORME}),
        "open_url" => {
            ouvrir_lien(&app, arg(0).as_str().unwrap_or(""));
            json!(true)
        }
        autre => return Err(format!("fonction inconnue : {autre}")),
    })
}

/// Réponse du canal interne « budget:// » : la page, ou une requête au moteur.
fn repondre(etat: &Etat, req: &tauri::http::Request<Vec<u8>>) -> Response<Vec<u8>> {
    let chemin = req.uri().path();
    let json = |st: u16, v: &Value| {
        Response::builder()
            .status(StatusCode::from_u16(st).unwrap_or(StatusCode::BAD_REQUEST))
            .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .body(serde_json::to_vec(v).unwrap())
            .unwrap()
    };
    if chemin.starts_with("/api/") {
        let complet = match req.uri().query() {
            Some(q) => format!("{chemin}?{q}"),
            None => chemin.to_string(),
        };
        let (st, v) = etat.moteur.requete(req.method().as_str(), &complet, req.body());
        return json(st, &v);
    }
    if chemin == "/" || chemin == "/index.html" {
        return Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .body(PAGE.to_vec())
            .unwrap();
    }
    json(404, &json!({"erreur": "introuvable"}))
}

fn menus(app: &AppHandle) -> tauri::Result<()> {
    let item = |id: &str, titre: &str, raccourci: Option<&str>| {
        let mut b = MenuItemBuilder::with_id(id, titre);
        if let Some(r) = raccourci {
            b = b.accelerator(r);
        }
        b.build(app)
    };
    let appli = SubmenuBuilder::new(app, "Budget perso")
        .item(&PredefinedMenuItem::about(app, Some("À propos de Budget perso"), None)?)
        .separator()
        .item(&item("parametres", "Paramètres…", Some("CmdOrCtrl+,"))?)
        .item(&item("verrouiller", "Verrouiller Budget perso", Some("CmdOrCtrl+L"))?)
        .separator()
        .item(&PredefinedMenuItem::hide(app, Some("Masquer Budget perso"))?)
        .item(&PredefinedMenuItem::hide_others(app, Some("Masquer les autres"))?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some("Quitter Budget perso"))?)
        .build()?;
    let fichier = SubmenuBuilder::new(app, "Fichier")
        .item(&item("importer", "Importer un relevé…", Some("CmdOrCtrl+O"))?)
        .item(&item("donnees", "Afficher les données dans le Finder", None)?)
        .separator()
        .item(&PredefinedMenuItem::close_window(app, Some("Fermer"))?)
        .build()?;
    let banque = SubmenuBuilder::new(app, "Banque")
        .item(&item("synchroniser", "Synchroniser maintenant", Some("CmdOrCtrl+S"))?)
        .separator()
        .item(&item("banques", "Mes banques…", Some("CmdOrCtrl+B"))?)
        .build()?;
    let edition = SubmenuBuilder::new(app, "Édition")
        .item(&PredefinedMenuItem::undo(app, Some("Annuler"))?)
        .item(&PredefinedMenuItem::redo(app, Some("Rétablir"))?)
        .separator()
        .item(&PredefinedMenuItem::cut(app, Some("Couper"))?)
        .item(&PredefinedMenuItem::copy(app, Some("Copier"))?)
        .item(&PredefinedMenuItem::paste(app, Some("Coller"))?)
        .item(&PredefinedMenuItem::select_all(app, Some("Tout sélectionner"))?)
        .build()?;
    let mut pres = SubmenuBuilder::new(app, "Présentation");
    for (n, (titre, _)) in ONGLETS.iter().enumerate() {
        pres = pres.item(&item(&format!("onglet-{n}"), titre, Some(&format!("CmdOrCtrl+{}", n + 1)))?);
    }
    let pres = pres
        .separator()
        .item(&item("actualiser", "Actualiser", Some("CmdOrCtrl+R"))?)
        .item(&item("discret", "Mode discret", Some("CmdOrCtrl+Shift+D"))?)
        .separator()
        .item(&item("agrandir", "Agrandir", Some("CmdOrCtrl+Plus"))?)
        .item(&item("reduire", "Réduire", Some("CmdOrCtrl+-"))?)
        .item(&item("taille-reelle", "Taille réelle", Some("CmdOrCtrl+0"))?)
        .build()?;
    let fen = SubmenuBuilder::new(app, "Fenêtre")
        .item(&PredefinedMenuItem::minimize(app, Some("Placer dans le Dock"))?)
        .item(&PredefinedMenuItem::maximize(app, Some("Zoom"))?)
        .build()?;
    let menu = MenuBuilder::new(app).items(&[&appli, &fichier, &banque, &edition, &pres, &fen]).build()?;
    app.set_menu(menu)?;
    Ok(())
}

const ONGLETS: &[(&str, &str)] = &[("Tableau de bord", "dash"), ("Solde", "solde"), ("Budget", "budget"), ("Mensualités", "subs"), ("Crédits", "credits")];

fn action_menu(app: &AppHandle, id: &str) {
    let etat = app.state::<Etat>();
    let zoom = |delta: Option<f64>| {
        let mut z = etat.zoom.lock().unwrap();
        *z = match delta {
            Some(d) => (*z + d).clamp(0.6, 1.8),
            None => 1.0,
        };
        if let Some(w) = fenetre(app) {
            let _ = w.set_zoom(*z);
        }
    };
    match id {
        "parametres" => page(app, "window.openSettings && window.openSettings()"),
        "verrouiller" => page(app, "window.lockApp && window.lockApp()"),
        "importer" => page(app, "document.getElementById('importCard').hidden=false;document.getElementById('file').click()"),
        "donnees" => traiter_message(app, &etat, "openData"),
        "synchroniser" => traiter_message(app, &etat, "sync"),
        "banques" => page(app, "window.openBankDialog && window.openBankDialog()"),
        "actualiser" => page(app, "location.reload()"),
        "discret" => page(app, "window.toggleDiscret && window.toggleDiscret()"),
        "agrandir" => zoom(Some(0.1)),
        "reduire" => zoom(Some(-0.1)),
        "taille-reelle" => zoom(None),
        _ if id.starts_with("onglet-") => {
            if let Some((_, t)) = id["onglet-".len()..].parse::<usize>().ok().and_then(|n| ONGLETS.get(n)) {
                page(app, &format!("window.showTab && window.showTab('{t}')"));
            }
        }
        _ => {}
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("budget", |ctx, req, repondeur| {
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                let etat = app.state::<Etat>();
                repondeur.respond(repondre(&etat, &req));
            });
        })
        .invoke_handler(tauri::generate_handler![fonction, message])
        .setup(|app| {
            let config = app.path().app_config_dir()?;
            let donnees = dossier_donnees(&config);
            std::fs::create_dir_all(&donnees)?;
            let base = std::env::var("BUDGET_DB").map(PathBuf::from).unwrap_or_else(|_| donnees.join("budget.db"));
            let fichier_prefs = config.join("preferences.json");
            if let Some(d) = fichier_prefs.parent() {
                std::fs::create_dir_all(d)?;
            }
            let lu: Value = std::fs::read(&fichier_prefs).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
            let prefs = Prefs {
                verrou: lu["verrou"].as_bool().unwrap_or(false),
                verrou_apres: lu["verrou_apres"].as_str().unwrap_or("0").to_string(),
                synchro_auto: lu["synchro_auto"].as_str().unwrap_or("6h").to_string(),
            };
            let verrou = prefs.verrou;
            let module_banque = banque::ModuleBanque::trouver(app.path().resource_dir().ok());
            app.manage(Etat {
                moteur: Moteur::new(&base),
                donnees,
                prefs: Mutex::new(prefs),
                fichier_prefs,
                sortie_premier_plan: Mutex::new(None),
                zoom: Mutex::new(1.0),
                module_banque,
                synchro_en_cours: AtomicBool::new(false),
                entree_synchro: Mutex::new(None),
                synchro_auto_faite: AtomicBool::new(false),
                mise_a_jour: Mutex::new(None),
            });
            mises_a_jour(app.handle().clone());
            #[cfg(target_os = "macos")]
            menus(app.handle())?;
            // Hors Mac : fond plein (pas d'effet de verre sous Linux ni Windows 10)
            let fond = if PLATEFORME == "macos" { "" } else {
                "document.addEventListener('DOMContentLoaded',()=>{const s=document.createElement('style');\
                 s.textContent='html,body{background:var(--bg)!important}';document.head.appendChild(s)});"
            };
            let init = format!(
                "window.__BP_PLATEFORME__ = {PLATEFORME:?};{}{fond}",
                if verrou { "document.documentElement.classList.add('locked');" } else { "" }
            );
            let url = WebviewUrl::CustomProtocol("budget://localhost/".parse().unwrap());
            #[allow(unused_mut)]
            let mut b = WebviewWindowBuilder::new(app, "main", url)
                .title("Budget perso")
                .inner_size(1240.0, 860.0)
                .min_inner_size(420.0, 500.0)
                .incognito(true)
                .initialization_script(&init)
                .on_page_load(|w, p| {
                    if p.event() == PageLoadEvent::Finished {
                        synchro_au_lancement(w.app_handle());
                    }
                });
            #[cfg(target_os = "macos")]
            {
                // Créée invisible : le fond en verre est posé avant le premier affichage (sinon la page,
                // déplacée dans une fenêtre déjà à l'écran, peut ne plus se redessiner)
                b = b.title_bar_style(tauri::TitleBarStyle::Transparent).hidden_title(true).transparent(true).visible(false);
            }
            let w = b.build()?;
            // Fond en verre sur toute la fenêtre, barre de titre comprise (coins arrondis, comme l'ancienne appli)
            #[cfg(target_os = "macos")]
            {
                if let Ok(f) = w.ns_window() {
                    natif::fenetre_en_verre(f);
                }
                w.show()?;
                let _ = w.set_focus();
            }
            let app2 = app.handle().clone();
            w.on_window_event(move |ev| {
                // Verrouillage après un temps passé dans une autre appli (réglage « Verrouiller après »)
                if let WindowEvent::Focused(actif) = ev {
                    let etat = app2.state::<Etat>();
                    let mut depuis = etat.sortie_premier_plan.lock().unwrap();
                    if !*actif {
                        *depuis = Some(Instant::now());
                    } else if let Some(t) = depuis.take() {
                        let p = etat.prefs.lock().unwrap().clone();
                        let minutes: u64 = p.verrou_apres.parse().unwrap_or(0);
                        if p.verrou && minutes > 0 && t.elapsed().as_secs() >= minutes * 60 {
                            page(&app2, "window.lockApp && window.lockApp()");
                        }
                    }
                }
            });
            Ok(())
        })
        .on_menu_event(|app, ev| action_menu(app, ev.id().as_ref()))
        .build(tauri::generate_context!())
        .expect("Budget perso n'a pas pu démarrer")
        .run(|app, ev| {
            // Windows : une mise à jour téléchargée et pas encore installée l'est en quittant
            if let tauri::RunEvent::Exit = ev {
                installer_mise_a_jour_en_attente(app);
            }
        });
}
