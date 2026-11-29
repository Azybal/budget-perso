"""Module bancaire de Budget perso (nouvelle appli Tauri) : lit les comptes à la banque avec Woob.

Lancé uniquement par l'appli, avec le Python caché qu'elle embarque :
    python -I -u synchro_banque.py <dossier woob>

Il n'écrit rien dans la base : il transmet à l'appli ce que la banque a renvoyé, et c'est le moteur Rust qui
l'enregistre (mêmes règles que l'ancien bank_sync.py : doublons, catégories, opérations à venir).

Entrée standard, première ligne (JSON) : la banque et ses identifiants, lus dans le trousseau par l'appli
    {"module": "cragr", "nom": "Crédit Agricole", "params": {"website": "...", "login": "...", "password": "..."}}
Ils restent en mémoire le temps de la connexion : jamais écrits dans un fichier, jamais passés en argument
ni en variable d'environnement, jamais affichés.
Lignes suivantes : réponses aux questions de la banque ({"id_du_champ": "valeur"}, ou {"_annuler": true}).

Sortie standard : une ligne JSON par évènement.
    status      {"message"}                                  étape en cours
    question    {"banque", "fields": [{"id", "label", "masked"}]}  la banque demande un code (SMS, carte…)
    validation  {"banque", "message"}                        la banque attend une validation dans son appli
    error       {"kind", "message"}                          échec (identifiants, action, indisponible…)
    compte      {"nom", "type", "solde", "operations", "a_venir"}  un compte lu
                operations / a_venir : [[date ISO, libellé, montant], …] ; a_venir = null s'il n'a pas été lu
    fin         {"banque"}                                   tous les comptes ont été lus
"""
import json
import os
import re
import sys
import unicodedata
from datetime import datetime

# Seules nos lignes JSON passent par la vraie sortie : ce que Woob ou ses modules affichent part ailleurs.
_SORTIE = os.fdopen(os.dup(1), "w", encoding="utf-8", buffering=1)
os.dup2(2, 1)
sys.stdout = sys.stderr
sys.stdin.reconfigure(encoding="utf-8")  # identifiants et codes : toujours en UTF-8 (Windows compris)

NOMS = {"cragr": "Crédit Agricole"}
EPARGNE = ("LIVRET", "LDDS", "LEP", "PEL", "CEL", "EPARGNE", "ASSURANCE VIE",
           "ASSURANCE-VIE", "PEA", "TITRE", "COMPTE A TERME", "COMPTE ESPECE")


def emit(event, **kw):
    _SORTIE.write(json.dumps({"event": event, **kw}, ensure_ascii=False) + "\n")
    _SORTIE.flush()


def lire_ligne():
    return sys.stdin.readline()


class Discret:
    """Progression de Woob (installation des modules) : seulement des messages d'étape, jamais de question."""

    def progress(self, percent, message):
        pass

    def error(self, message):
        pass

    def prompt(self, message):
        return False


def guess_kind(name):
    sans = "".join(c for c in unicodedata.normalize("NFKD", name or "") if not unicodedata.combining(c))
    return "epargne" if any(w in sans.upper() for w in EPARGNE) else "courant"


def build_backend(dossier, module, params):
    # Woob, ses modules et l'état des sessions vivent dans le dossier de données : rien dans ~/.config.
    from woob.core import Woob
    from woob.tools.storage import StandardStorage
    os.makedirs(os.path.join(dossier, "sessions"), exist_ok=True)
    w = Woob(workdir=dossier, datadir=dossier)
    info = w.repositories.get_module_info(module)
    if not info or not info.is_installed():
        emit("status", message="Installation du module de connexion de la banque…")
        w.repositories.update_repositories(Discret())
        info = w.repositories.get_module_info(module)
        if not info or not info.is_installed():
            w.repositories.install(module, Discret())
    # La session est gardée (fichier local, lisible seulement par ton compte) pour que la banque
    # ne redemande pas une double authentification à chaque synchronisation.
    storage = StandardStorage(os.path.join(dossier, "sessions", f"{module}.yaml"))
    return w.build_backend(module, params=params, name=module, storage=storage)


def enable_interactive(backend):
    """Mode interactif : la banque peut demander un code SMS ou une validation dans son appli."""
    if "request_information" in backend.config and backend.config["request_information"].get() is None:
        backend.config["request_information"].set({})


def account_name(bank, acc):
    label = (acc.label or "Compte").strip()
    suffix = str(acc.id or "")[-4:]
    return f"{bank} · {label}" + (f" ({suffix})" if suffix else "")


def account_kind(acc, name):
    """courant / epargne / carte, d'après le type fourni par la banque (sinon d'après le nom)."""
    t = getattr(acc, "type", None)
    try:
        from woob.capabilities.bank import Account
        if t in (Account.TYPE_CHECKING, Account.TYPE_JOINT):
            return "courant"
        if t == Account.TYPE_CARD:
            return "carte"
        if t not in (None, Account.TYPE_UNKNOWN):
            return "epargne"
    except Exception:  # noqa: BLE001
        pass
    return guess_kind(name)


def to_float(v):
    try:
        return round(float(v), 2)
    except (TypeError, ValueError):
        return None


def en_jour(d):
    return d.date() if isinstance(d, datetime) else d


def connect_accounts(backend, bank):
    """Récupère la liste des comptes en gérant la double authentification. Renvoie None en cas d'échec
    (l'erreur a déjà été signalée)."""
    from woob.exceptions import (ActionNeeded, BrowserIncorrectPassword, BrowserPasswordExpired,
                                 BrowserQuestion, BrowserRedirect, BrowserUnavailable, DecoupledValidation,
                                 NeedInteractive)
    for _ in range(6):
        try:
            return list(backend.iter_accounts())
        except BrowserQuestion as q:
            fields = [{"id": f.id, "label": str(f.label or getattr(f, "description", "") or f.id),
                       "masked": bool(getattr(f, "masked", False))} for f in q.fields]
            emit("question", banque=bank, fields=fields)
            line = lire_ligne()
            if not line:
                emit("error", kind="annule", message="Connexion annulée.")
                return None
            answer = json.loads(line)
            if answer.get("_annuler"):
                emit("error", kind="annule", message="Connexion annulée.")
                return None
            for f in q.fields:
                backend.config[f.id].set(str(answer.get(f.id, "")))
            answer.clear()
        except DecoupledValidation as e:
            emit("validation", banque=bank,
                 message=(str(e) or "Valide la connexion dans l'application de ta banque.") + " L'appli attend ta validation…")
            if "resume" in backend.config:
                backend.config["resume"].set(True)
        except BrowserIncorrectPassword:
            emit("error", kind="identifiants",
                 message=f"Identifiants refusés par {bank}. Attention : après plusieurs erreurs, la banque bloque l'accès en ligne.")
            return None
        except BrowserPasswordExpired:
            emit("error", kind="action", message=f"{bank} demande de changer ton mot de passe : fais-le sur son site, puis reconnecte-toi.")
            return None
        except BrowserRedirect:
            emit("error", kind="action", message=f"{bank} demande une connexion par une page web spéciale, pas encore prise en charge.")
            return None
        except NeedInteractive:
            emit("error", kind="validation", message=f"{bank} demande une double authentification : relance la synchronisation depuis l'appli.")
            return None
        except ActionNeeded as e:
            emit("error", kind="action", message=f"{bank} demande une action : connecte-toi une fois sur son site depuis ton navigateur, "
                                                 f"puis relance la synchronisation. ({e})")
            return None
        except BrowserUnavailable as e:
            emit("error", kind="indisponible", message=f"Site de {bank} indisponible pour le moment : {e}")
            return None
    emit("error", kind="validation", message=f"{bank} : la double authentification n'a pas abouti. Réessaie dans un moment.")
    return None


def lire_operations(iterateur, dates_secours=("rdate",)):
    """[[date, libellé, montant], …] : opérations complètes seulement (date, libellé et montant)."""
    out = []
    for tr in iterateur:
        d = tr.date
        for attr in dates_secours:
            d = d or getattr(tr, attr, None)
        d = en_jour(d) if d else None
        amt = to_float(tr.amount)
        label = (getattr(tr, "raw", None) or tr.label or "").strip()
        if amt is None or not label:
            continue
        out.append([d.isoformat() if d else None, label, amt])
    return out


def sync(dossier, creds):
    module = creds["module"]
    bank = creds.get("nom") or NOMS.get(module, module)
    params = dict(creds.get("params") or {})
    emit("status", message=f"Connexion à {bank}…")
    try:
        backend = build_backend(dossier, module, params)
    except Exception as e:  # noqa: BLE001
        return emit("error", kind="interne", message=f"Module de connexion de {bank} indisponible : {type(e).__name__} : {e}")
    finally:
        params.clear()
    try:
        enable_interactive(backend)
        accounts = connect_accounts(backend, bank)
        if accounts is None:
            return
        for acc in accounts:
            name = account_name(bank, acc)
            emit("status", message=f"Lecture de « {name} »…")
            try:
                # Historique : une opération sans date est écartée (comme avant)
                ops = [o for o in lire_operations(backend.iter_history(acc)) if o[0]]
            except NotImplementedError:
                ops = []  # compte sans historique (ex. assurance-vie)
            kind = account_kind(acc, name)
            a_venir = None
            if kind == "courant":
                # Opérations à venir (paiements carte pas encore débités, prélèvements programmés) ;
                # sans date : l'appli prend la date du jour
                try:
                    a_venir = lire_operations(backend.iter_coming(acc), ("rdate", "vdate"))
                except NotImplementedError:
                    pass
                except Exception as e:  # noqa: BLE001 — la synchro continue même si cette page change
                    emit("status", message=f"Opérations à venir non lues ({type(e).__name__})")
            emit("compte", nom=name, type=kind, solde=to_float(acc.balance), operations=ops, a_venir=a_venir)
    finally:
        try:
            backend.deinit()  # enregistre l'état de session (évite une nouvelle double authentification)
        except Exception:  # noqa: BLE001
            pass
    emit("fin", banque=bank)


def main():
    os.umask(0o077)
    if len(sys.argv) != 2 or not os.path.isabs(sys.argv[1]):
        emit("error", kind="interne", message="Dossier de connexion bancaire manquant.")
        return
    line = lire_ligne()
    try:
        creds = json.loads(line)
        assert re.fullmatch(r"[a-z0-9_]+", creds.get("module") or "") and creds.get("params")
    except Exception:  # noqa: BLE001
        emit("error", kind="interne", message="Identifiants manquants.")
        return
    del line
    try:
        sync(sys.argv[1], creds)
    except Exception as e:  # noqa: BLE001
        # On n'affiche jamais les identifiants : uniquement le type d'erreur et son message.
        emit("error", kind="interne", message=f"{type(e).__name__} : {e}")
    finally:
        (creds.get("params") or {}).clear()
        creds.clear()


if __name__ == "__main__":
    main()
