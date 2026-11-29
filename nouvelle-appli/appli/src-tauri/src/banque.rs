//! Synchronisation bancaire : lance le module bancaire caché (Python autonome + Woob) pour une banque,
//! lui passe les identifiants par un tuyau privé, relaie ses évènements à la page et fait enregistrer
//! chaque compte lu par le moteur Rust.

use budget_moteur::synchro::CompteBanque;
use budget_moteur::Moteur;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;

/// Le module bancaire : son Python et son script.
#[derive(Clone)]
pub struct ModuleBanque {
    pub python: PathBuf,
    pub script: PathBuf,
}

impl ModuleBanque {
    /// Dans les ressources de l'appli (dossier « banque »). En essai seulement : variables d'environnement.
    pub fn trouver(ressources: Option<PathBuf>) -> Option<ModuleBanque> {
        #[cfg(debug_assertions)]
        if let (Some(p), Some(s)) = (std::env::var_os("BUDGET_BANQUE_PYTHON"), std::env::var_os("BUDGET_BANQUE_SCRIPT")) {
            return Some(ModuleBanque { python: p.into(), script: s.into() });
        }
        let d = ressources?.join("banque");
        let python = if cfg!(windows) { d.join("python").join("python.exe") } else { d.join("python").join("bin").join("python3") };
        let script = d.join("synchro_banque.py");
        (python.is_file() && script.is_file()).then_some(ModuleBanque { python, script })
    }
}

/// Comment s'est terminée la synchro d'une banque.
#[derive(Debug, PartialEq)]
pub enum Issue {
    Terminee,
    Erreur,
}

/// Synchronise une banque. `envoyer` reçoit chaque évènement pour la page (status, question, validation,
/// error, done). `entree` garde le tuyau vers le module, pour transmettre les codes de vérification.
pub fn synchroniser(module: &ModuleBanque, woob: &Path, moteur: &Moteur, identifiants: Value,
                    entree: &Mutex<Option<ChildStdin>>, mut envoyer: impl FnMut(Value)) -> Issue {
    let id = identifiants["module"].as_str().unwrap_or("").to_string();
    let banque = identifiants["nom"].as_str().unwrap_or(&id).to_string();
    let site = identifiants["params"]["website"].as_str().map(String::from);
    let depuis = moteur.synchro_depuis(&id);
    let erreur_interne = |m: String| json!({"event": "error", "kind": "interne", "message": m});

    let _ = std::fs::create_dir_all(woob);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(woob, std::fs::Permissions::from_mode(0o700));
    }
    let mut cmd = Command::new(&module.python);
    cmd.arg("-I").arg("-u").arg(&module.script).arg(woob)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .env_remove("PYTHONPATH").env_remove("PYTHONHOME");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // sans fenêtre de console
    }
    let mut enfant = match cmd.spawn() {
        Ok(e) => e,
        Err(e) => {
            envoyer(erreur_interne(format!("Impossible de lancer le module bancaire : {e}")));
            return Issue::Erreur;
        }
    };
    // Les identifiants passent par le tuyau privé vers le module, puis sont effacés de la mémoire.
    let mut tuyau = enfant.stdin.take().unwrap();
    let mut ligne = serde_json::to_vec(&identifiants).unwrap_or_default();
    drop(identifiants);
    ligne.push(b'\n');
    let ecrit = tuyau.write_all(&ligne).and_then(|_| tuyau.flush());
    ligne.iter_mut().for_each(|o| *o = 0);
    if ecrit.is_err() {
        let _ = enfant.kill();
        let _ = enfant.wait();
        envoyer(erreur_interne("Le module bancaire n'a pas pu démarrer.".into()));
        return Issue::Erreur;
    }
    *entree.lock().unwrap() = Some(tuyau);

    let mut issue = None;
    let mut comptes = Vec::new();
    let mut nouvelles = 0i64;
    for l in BufReader::new(enfant.stdout.take().unwrap()).lines() {
        let Ok(l) = l else { break };
        let Ok(ev) = serde_json::from_str::<Value>(&l) else { continue };
        match ev["event"].as_str().unwrap_or("") {
            "compte" => {
                let enregistre = CompteBanque::depuis_json(&ev).and_then(|c| {
                    let n = moteur.synchro_compte(&c, depuis)?;
                    Ok((c, n))
                });
                match enregistre {
                    Ok((c, n)) => {
                        nouvelles += n;
                        comptes.push(json!({"compte": c.nom, "solde": c.solde, "nouvelles": n}));
                    }
                    Err(e) => {
                        envoyer(erreur_interne(format!("Enregistrement impossible : {}", e.texte())));
                        issue = Some(Issue::Erreur);
                        let _ = enfant.kill();
                        break;
                    }
                }
            }
            "fin" => {
                if let Err(e) = moteur.synchro_terminee(&id, &banque, nouvelles, comptes.clone(), site.as_deref()) {
                    envoyer(erreur_interne(format!("Enregistrement impossible : {}", e.texte())));
                    issue = Some(Issue::Erreur);
                } else {
                    envoyer(json!({"event": "done", "banque": banque, "nouvelles": nouvelles, "comptes": comptes}));
                    issue = Some(Issue::Terminee);
                }
            }
            "error" => {
                issue = Some(Issue::Erreur);
                envoyer(ev);
            }
            _ => envoyer(ev),
        }
    }
    entree.lock().unwrap().take();
    let _ = enfant.wait();
    issue.unwrap_or_else(|| {
        envoyer(erreur_interne("Le module bancaire s'est arrêté sans répondre.".into()));
        Issue::Erreur
    })
}

/// Transmet une ligne (code de vérification, annulation) au module en cours.
pub fn repondre(entree: &Mutex<Option<ChildStdin>>, v: &Value) -> bool {
    let mut g = entree.lock().unwrap();
    let Some(t) = g.as_mut() else { return false };
    let mut ligne = serde_json::to_vec(v).unwrap_or_default();
    ligne.push(b'\n');
    let ok = t.write_all(&ligne).and_then(|_| t.flush()).is_ok();
    ligne.iter_mut().for_each(|o| *o = 0);
    ok
}

/// Essais de toute la chaîne avec la banque fictive (budget-rust/banque/essais), sur la base de démonstration.
/// Python utilisé : BUDGET_ESSAI_PYTHON, sinon le module fabriqué (banque/sortie), sinon l'appli actuelle.
#[cfg(test)]
mod essais {
    use super::*;
    use chrono::NaiveDate;

    fn racine() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn python() -> PathBuf {
        if let Some(p) = std::env::var_os("BUDGET_ESSAI_PYTHON") {
            return p.into();
        }
        let fabrique = racine().join("banque/sortie/python/bin/python3");
        if fabrique.is_file() { fabrique } else { racine().join("../budget/.venv/bin/python") }
    }

    struct Essai {
        _dossier: tempfile::TempDir,
        woob: PathBuf,
        moteur: Moteur,
        module: ModuleBanque,
    }

    fn essai() -> Essai {
        let dossier = tempfile::tempdir().unwrap();
        let base = dossier.path().join("budget.db");
        std::fs::copy(racine().join("references/demo/base.db"), &base).unwrap();
        let woob = dossier.path().join("woob");
        std::fs::create_dir_all(&woob).unwrap();
        let depot = racine().join("banque/essais/modules").canonicalize().unwrap();
        std::fs::write(woob.join("sources.list"), format!("file://{}\n", depot.display())).unwrap();
        let module = ModuleBanque { python: python(), script: racine().join("banque/synchro_banque.py") };
        let moteur = Moteur::avec_date(&base, NaiveDate::from_ymd_opt(2026, 11, 29).unwrap());
        Essai { _dossier: dossier, woob, moteur, module }
    }

    fn identifiants(login: &str) -> Value {
        json!({"module": "fictive", "nom": "Fictive", "params": {"login": login, "password": "secret"}})
    }

    /// Lance une synchro ; `code` : réponse à la question de la banque (None : annuler).
    fn lancer(e: &Essai, login: &str, code: Option<&str>) -> (Issue, Vec<Value>) {
        let entree = Mutex::new(None);
        let mut evs = Vec::new();
        let issue = synchroniser(&e.module, &e.woob, &e.moteur, identifiants(login), &entree, |ev| {
            if ev["event"] == "question" {
                let r = match code { Some(c) => json!({"code": c}), None => json!({"_annuler": true}) };
                assert!(repondre(&entree, &r));
            }
            evs.push(ev);
        });
        (issue, evs)
    }

    #[test]
    fn code_sms_puis_comptes() {
        let e = essai();
        let (issue, evs) = lancer(&e, "ok", Some("123456"));
        assert_eq!(issue, Issue::Terminee, "{evs:?}");
        let types: Vec<&str> = evs.iter().filter_map(|v| v["event"].as_str()).collect();
        assert!(types.contains(&"question"), "{types:?}");
        let fin = evs.iter().find(|v| v["event"] == "done").expect("pas de fin");
        assert_eq!(fin["nouvelles"], 6, "{fin}");
        assert_eq!(fin["comptes"].as_array().unwrap().len(), 3);

        // Les comptes et opérations sont dans la base, avec les opérations à venir
        let (_, comptes) = e.moteur.requete("GET", "/api/accounts", b"");
        let cheques = comptes.as_array().unwrap().iter().find(|c| c["name"] == "Fictive · Compte Chèques (4521)").expect("compte absent");
        assert_eq!(cheques["operations"], 5);
        assert_eq!(cheques["solde"], 812.37);
        let (_, a_venir) = e.moteur.requete("GET", "/api/coming", b"");
        let a_venir: Vec<&Value> = a_venir.as_array().unwrap().iter().filter(|c| c["compte"] == "Fictive · Compte Chèques (4521)").collect();
        assert_eq!(a_venir.len(), 2, "{a_venir:?}");
        assert!(a_venir.iter().any(|c| c["date"] == "2026-11-29" && c["montant"] == -19.99));
        let (_, etat) = e.moteur.requete("GET", "/api/bank-status", b"");
        assert_eq!(etat["resultat"]["nouvelles"], 6);

        // Synchro suivante : rien de nouveau (doublons écartés, vieilles opérations ignorées)
        let (issue, evs) = lancer(&e, "ok", Some("123456"));
        assert_eq!(issue, Issue::Terminee);
        assert_eq!(evs.iter().find(|v| v["event"] == "done").unwrap()["nouvelles"], 0);
    }

    #[test]
    fn validation_dans_l_appli_de_la_banque() {
        let e = essai();
        let (issue, evs) = lancer(&e, "validation", None);
        assert_eq!(issue, Issue::Terminee, "{evs:?}");
        assert!(evs.iter().any(|v| v["event"] == "validation"));
    }

    #[test]
    fn identifiants_refuses() {
        let e = essai();
        let (issue, evs) = lancer(&e, "refuse", None);
        assert_eq!(issue, Issue::Erreur);
        assert_eq!(evs.last().unwrap()["kind"], "identifiants", "{evs:?}");
        let (_, etat) = e.moteur.requete("GET", "/api/bank-status", b"");
        assert!(etat["derniere_synchro"].is_null(), "un échec ne doit pas compter comme synchro : {etat}");
    }

    #[test]
    fn code_annule() {
        let e = essai();
        let (issue, evs) = lancer(&e, "ok", None);
        assert_eq!(issue, Issue::Erreur);
        assert_eq!(evs.last().unwrap()["kind"], "annule", "{evs:?}");
    }

    #[test]
    fn erreur_du_site() {
        let e = essai();
        let (issue, evs) = lancer(&e, "plante", None);
        assert_eq!(issue, Issue::Erreur);
        let m = evs.last().unwrap()["message"].as_str().unwrap().to_string();
        assert!(m.contains("RuntimeError") && !m.contains("secret"), "{m}");
    }

    #[test]
    fn module_absent() {
        let mut e = essai();
        e.module.python = PathBuf::from("/nulle/part/python3");
        let (issue, evs) = lancer(&e, "ok", None);
        assert_eq!(issue, Issue::Erreur);
        assert_eq!(evs.last().unwrap()["kind"], "interne");
    }
}
