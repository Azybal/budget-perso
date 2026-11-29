"""Fabrique le module bancaire caché de la nouvelle appli : un Python officiel autonome + Woob + synchro_banque.py.

    python3 budget-rust/banque/fabriquer.py

Résultat dans budget-rust/banque/sortie/ (pour le système sur lequel on le lance), embarqué ensuite par Tauri
dans l'appli (dossier « banque » des ressources). Personne n'a besoin d'installer Python.

- Python : version « install_only_stripped » de python-build-standalone (Astral, celle qu'utilise uv),
  vérifiée par son empreinte SHA-256 avant d'être utilisée.
- Composants (requirements.txt) : uniquement des paquets précompilés (« wheels »), aucun script d'installation lancé.
- Rien de personnel n'entre dans le module : ni données, ni identifiants, ni dossier Woob.
"""
import hashlib
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import urllib.request

ICI = os.path.dirname(os.path.abspath(__file__))
CACHE = os.path.join(ICI, "cache")
SORTIE = os.path.join(ICI, "sortie")

PYTHON = "3.12.16"
PUBLICATION = "20261124"
EMPREINTES = {
    "aarch64-apple-darwin": "9d6d9d0d85feda3f9cb4eb3e048f0fed21ed280feda087927eaa4fbc7124826f",
    "x86_64-apple-darwin": "6d7ef4efa1adf65f312e6e865040ce03ef8a4bd7e1b45415193295c9ffc0dbdd",
    "x86_64-pc-windows-msvc": "96694b50dcfde13d56e40346ddaa552a9cd650290e9b933cecf83c1d82226960",
    "x86_64-unknown-linux-gnu": "7e1adaea26c959d13aa1120be1ae62a1ea1bb52adcb382679fffe9217e22adff",
}
# Parties de Python inutiles pour la synchro (allège le module)
INUTILES = ["test", "idlelib", "tkinter", "turtledemo", "turtle.py", "ensurepip", "lib2to3", "pydoc_data", "venv"]


def cible():
    machine = platform.machine().lower()
    if sys.platform == "darwin":
        return "aarch64-apple-darwin" if machine in ("arm64", "aarch64") else "x86_64-apple-darwin"
    if sys.platform == "win32":
        return "x86_64-pc-windows-msvc"
    return "x86_64-unknown-linux-gnu"


def telecharger(triple):
    nom = f"cpython-{PYTHON}+{PUBLICATION}-{triple}-install_only_stripped.tar.gz"
    chemin = os.path.join(CACHE, nom)
    if not os.path.exists(chemin):
        os.makedirs(CACHE, exist_ok=True)
        url = f"https://github.com/astral-sh/python-build-standalone/releases/download/{PUBLICATION}/{nom}"
        print(f"Téléchargement de {nom}…")
        with urllib.request.urlopen(url, timeout=120) as r, open(chemin + ".part", "wb") as f:
            shutil.copyfileobj(r, f)
        os.replace(chemin + ".part", chemin)
    h = hashlib.sha256(open(chemin, "rb").read()).hexdigest()
    if h != EMPREINTES[triple]:
        os.remove(chemin)
        sys.exit(f"Empreinte incorrecte pour {nom} : fichier supprimé, rien n'a été utilisé.")
    return chemin


def supprimer(chemin):
    if os.path.isdir(chemin) and not os.path.islink(chemin):
        shutil.rmtree(chemin)
    elif os.path.lexists(chemin):
        os.remove(chemin)


def main():
    triple = sys.argv[1] if len(sys.argv) > 1 else cible()
    archive = telecharger(triple)
    supprimer(SORTIE)
    os.makedirs(SORTIE)
    with tarfile.open(archive) as t:
        t.extractall(SORTIE, filter="data")
    racine = os.path.join(SORTIE, "python")
    windows = triple.endswith("windows-msvc")
    exe = os.path.join(racine, "python.exe") if windows else os.path.join(racine, "bin", "python3")
    lib = os.path.join(racine, "Lib") if windows else os.path.join(racine, "lib", f"python{PYTHON.rsplit('.', 1)[0]}")

    print("Installation de Woob et de ses composants…")
    env = dict(os.environ, PIP_DISABLE_PIP_VERSION_CHECK="1", PYTHONNOUSERSITE="1")
    env.pop("PYTHONPATH", None)
    subprocess.run([exe, "-I", "-m", "pip", "install", "--quiet", "--no-cache-dir", "--only-binary=:all:",
                    "--no-warn-script-location", "-r", os.path.join(ICI, "requirements.txt")], check=True, env=env)
    subprocess.run([exe, "-I", "-m", "pip", "uninstall", "--quiet", "-y", "pip"], check=True, env=env)

    # Allègement : parties inutiles de Python, en-têtes, documentation, outils en ligne de commande
    for n in INUTILES:
        supprimer(os.path.join(lib, n))
    for d in ("include", "share", os.path.join("lib", "pkgconfig"), "Scripts", "tcl", "libs"):
        supprimer(os.path.join(racine, d))
    if not windows:
        for f in os.listdir(os.path.join(racine, "bin")):
            if f not in ("python3", f"python{PYTHON.rsplit('.', 1)[0]}"):
                supprimer(os.path.join(racine, "bin", f))
        for f in os.listdir(os.path.join(racine, "lib")):
            # Sur Mac, python3 est autonome : la bibliothèque partagée ne sert qu'aux programmes qui l'intègrent
            if f.startswith(("libtcl", "libtk", "tcl", "tk", "itcl", "thread")) or (sys.platform == "darwin" and f.startswith("libpython")):
                supprimer(os.path.join(racine, "lib", f))
    dyn = os.path.join(racine, "DLLs") if windows else os.path.join(lib, "lib-dynload")
    for f in os.listdir(dyn):
        if f.startswith(("_tkinter", "tcl", "tk", "_test", "xxlimited", "_xxtestfuzz")):
            supprimer(os.path.join(dyn, f))
    # Traductions : on garde le français et les langues des banques européennes (montants, dates, pays)
    paquets = os.path.join(lib, "site-packages")
    garder = ("root", "fr", "en", "de", "es", "it", "nl")
    donnees_babel = os.path.join(paquets, "babel", "locale-data")
    for f in os.listdir(donnees_babel):
        if f.endswith(".dat") and f.split(".")[0].split("_")[0] not in garder:
            supprimer(os.path.join(donnees_babel, f))
    trad = os.path.join(paquets, "pycountry", "locales")
    for f in os.listdir(trad):
        if f.split("_")[0] not in garder:
            supprimer(os.path.join(trad, f))
    supprimer(os.path.join(paquets, "lxml", "includes"))
    for dossier, _, fichiers in os.walk(paquets):
        for f in fichiers:
            if f.endswith((".pyx", ".pxd", ".pxi", ".h", ".c")):
                supprimer(os.path.join(dossier, f))
    for dossier, sous, _ in os.walk(racine):
        for s in list(sous):
            if s == "__pycache__":
                shutil.rmtree(os.path.join(dossier, s))
                sous.remove(s)

    shutil.copy2(os.path.join(ICI, "synchro_banque.py"), os.path.join(SORTIE, "synchro_banque.py"))
    # Précompilation : démarrage plus rapide (les fichiers .pyc sont rangés à côté des sources)
    subprocess.run([exe, "-I", "-m", "compileall", "-q", "-j", "0", lib, os.path.join(SORTIE, "synchro_banque.py")],
                   check=True, env=env)

    essai = ("import woob, woob.core, woob.capabilities.bank, lxml.etree, requests, Cryptodome, jose, schwifty, "
             "chompjs, cryptography, PIL, yaml, ssl, sqlite3; print(woob.__version__)")
    v = subprocess.run([exe, "-I", "-c", essai], check=True, capture_output=True, text=True, env=env).stdout.strip()
    with open(os.path.join(SORTIE, "version.txt"), "w", encoding="utf-8") as f:
        f.write(f"python {PYTHON} ({PUBLICATION}, {triple})\nwoob {v}\n")
    taille = sum(os.lstat(os.path.join(d, x)).st_size for d, _, fs in os.walk(SORTIE) for x in fs)
    nb = sum(len(fs) for _, _, fs in os.walk(SORTIE))
    print(f"Module bancaire prêt : {SORTIE} ({taille / 1e6:.0f} Mo, {nb} fichiers, Woob {v})")


if __name__ == "__main__":
    main()
