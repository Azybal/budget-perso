<div align="center">

# Budget perso

**Ton budget, connecté à ta banque. Tes données restent chez toi.**

Un logiciel de budget personnel pour Windows, macOS et Linux qui se connecte directement à ta banque,
calcule ton solde de fin de mois, suit tes abonnements et tes crédits, sans aucun serveur ni intermédiaire.

[Télécharger pour Windows](https://github.com/Azybal/budget-perso/releases/latest/download/Budget-perso-Windows.exe) ·
[Télécharger pour macOS](https://github.com/Azybal/budget-perso/releases/latest/download/Budget-perso-macOS.dmg) ·
[Télécharger pour Linux](https://github.com/Azybal/budget-perso/releases/latest/download/Budget-perso-Linux.AppImage)

</div>

> [!IMPORTANT]
> **Pour installer Budget perso**, télécharge le fichier de ton système avec les liens ci-dessus, ou dans la partie
> **Assets** de la [dernière version](https://github.com/Azybal/budget-perso/releases/latest) :
> `Budget-perso-Windows.exe`, `Budget-perso-macOS.dmg` ou `Budget-perso-Linux.AppImage` (ou `budget-perso_amd64.deb`).
>
> Les liens **Source code (zip / tar.gz)** ajoutés par GitHub contiennent seulement le code source, pas l'appli.

---

## Ce que fait Budget perso

| | |
|---|---|
| **Tableau de bord** | Ton solde actuel en grand, et juste en dessous le solde une fois passées les opérations à venir. Dépenses depuis ta dernière paie, rentrées du mois, abonnements et charges fixes, historique sur 12 mois, dépenses par catégorie, prochains prélèvements. |
| **Solde prévisionnel** | Ce qu'il te restera à la fin du mois : solde actuel − prélèvements et crédits à venir + salaire et rentrées attendues (− dépenses du quotidien estimées, si tu le souhaites). Il affiche aussi la veille de ta paie, pour voir venir un découvert. |
| **Opérations à venir** | Les paiements par carte pas encore débités et les prélèvements programmés, tels que ta banque les annonce. Ils sont pris en compte dans le prévisionnel. |
| **Budget** | Un budget par catégorie (courses, transport, sorties…) qui se remplit tout seul avec tes dépenses : dépensé, reste, barre de progression. Ajoute, renomme ou supprime tes catégories. Clique sur une catégorie pour voir ses dépenses du mois, y ranger d'autres dépenses en un clic et choisir des mots-clés : les prochaines dépenses du même marchand y iront automatiquement. |
| **Mensualités** | Ta liste d'abonnements, de charges fixes et de rentrées régulières : prochain prélèvement, dernier paiement constaté, hausse de prix. Tu peux modifier le prix ou la date, ou résilier. Un abonnement sans paiement depuis plus de 2 mois (délai réglable) passe automatiquement en « arrêté ». |
| **Crédits** | Tes crédits en cours : reste à rembourser, mensualités restantes, fin estimée. Les mensualités sont déduites automatiquement quand elles passent sur ton compte. |
| **On me doit** | L'argent que des proches te doivent, déduit automatiquement quand ils te remboursent. |
| **Dépenses prévues** | Une dépense ou une rentrée exceptionnelle à venir est comptée dans le mois concerné, puis marquée « payée » toute seule. |
| **Ton mois à toi** | Ton mois peut commencer le jour de ta paie (par exemple du 25 au 24). Un salaire versé en avance avant un week-end reste dans le bon mois. |
| **Plusieurs banques** | Connecte plusieurs banques : tous tes comptes sont réunis au même endroit. |
| **Sans banque aussi** | Tu peux importer les relevés CSV ou OFX de n'importe quelle banque. |
| **Alertes** | Une barre de budget passe en orange à l'approche de la limite, et le tableau de bord te prévient si ton solde ou ta fin de mois passe sous le seuil que tu choisis. |
| **Paramètres** | Une fenêtre complète (bouton engrenage) : thème clair, sombre ou automatique, couleur d'accentuation au choix (6 couleurs ou une roue des couleurs), taille du texte, animations, effet de verre, centimes, mode discret qui floute les montants, synchronisation automatique, export de tes opérations en CSV, sauvegarde complète, et une recherche dans tous les réglages. |

L'interface est soignée : style Apple, effet de verre, thème clair ou sombre, et des animations fluides.

---

## Tes données ne quittent jamais ton ordinateur

- **100 % local.** Opérations, soldes, abonnements et crédits sont dans une base de données sur ton ordinateur, dans un dossier accessible uniquement à ton compte.
- **Pas de serveur, pas de compte, pas de pub, pas de statistiques d'utilisation.** Personne d'autre que toi ne voit tes chiffres, pas même l'auteur du logiciel.
- **Connexion directe à ta banque.** Ton ordinateur se connecte lui-même au site de ta banque, sans agrégateur ni intermédiaire.
- **Identifiants dans le trousseau du système** : Gestionnaire d'identification sous Windows, Trousseau sous macOS, GNOME Keyring ou KWallet sous Linux. Ils sont chiffrés, liés à ta session, et jamais écrits dans un fichier. Si ta banque les refuse, ils sont effacés aussitôt pour éviter un blocage de ton accès.
- **Fenêtre privée.** L'interface s'affiche dans une vraie fenêtre (pas ton navigateur) qui ne garde ni cache ni cookies. Le moteur est à l'intérieur de l'appli : aucun port réseau n'est ouvert, rien n'est accessible depuis l'extérieur.

**Ce que le logiciel contacte, et rien d'autre :**
- le site de ta banque, pendant une synchronisation ;
- GitHub, pour savoir s'il existe une mise à jour (rien de tes données n'est envoyé) ;
- la première fois que tu connectes une banque : le module de connexion de cette banque (Woob).

---

## Banques prises en charge

Crédit Agricole (les 39 caisses régionales) · BNP Paribas · Hello bank! · Société Générale / SG · LCL · Crédit Mutuel · CIC ·
Caisse d'Épargne · Banque Populaire · La Banque Postale · BoursoBank · Fortuneo · BRED · Crédit Coopératif ·
Crédit Mutuel de Bretagne · Crédit Mutuel du Sud-Ouest · AXA Banque · BforBank · Allianz Banque · CCF · N26 ·
Orange Bank · Ma French Bank · La Nef

La double authentification est prise en charge :
- **code reçu par SMS ou carte** : une fenêtre s'ouvre pour le saisir ;
- **validation dans l'appli de ta banque** : le logiciel attend que tu valides sur ton téléphone.

La session est gardée sur ton ordinateur pour que ta banque ne redemande pas un code à chaque fois.

> La connexion bancaire repose sur [Woob](https://woob.tech), un outil libre qui lit le site de ta banque comme tu le ferais.
> Ce n'est pas un accès « officiel » (DSP2) : si une banque modifie son site, la synchronisation peut cesser de fonctionner
> le temps que le module soit corrigé. L'import de relevés CSV ou OFX marche toujours.

---

## Installation

| Système | Fichier | Installation |
|---|---|---|
| **Windows 10 / 11** | [Budget-perso-Windows.exe](https://github.com/Azybal/budget-perso/releases/latest/download/Budget-perso-Windows.exe) | Double-clique sur le fichier : l'appli s'installe pour ton compte, sans droits administrateur. Si Windows affiche « Windows a protégé votre ordinateur », clique sur *Informations complémentaires* puis *Exécuter quand même* (l'appli n'est pas signée par un éditeur payant). |
| **macOS 11 et plus** (Apple Silicon) | [Budget-perso-macOS.dmg](https://github.com/Azybal/budget-perso/releases/latest/download/Budget-perso-macOS.dmg) | Ouvre le fichier et glisse **Budget perso** dans Applications. Au premier lancement : clic droit sur l'appli > *Ouvrir*. |
| **Linux** (x86_64) | [Budget-perso-Linux.AppImage](https://github.com/Azybal/budget-perso/releases/latest/download/Budget-perso-Linux.AppImage) ou [.deb](https://github.com/Azybal/budget-perso/releases/latest/download/budget-perso_amd64.deb) | `chmod +x Budget-perso-Linux.AppImage && ./Budget-perso-Linux.AppImage`, ou `sudo apt install ./budget-perso_amd64.deb`. Il faut un trousseau sécurisé (GNOME Keyring ou KWallet). |

Rien d'autre à installer : le moteur (en Rust) et le module de connexion bancaire (Woob, avec sa propre copie de Python, invisible) sont dans l'appli.

Ensuite, ouvre **Budget perso**, clique sur **Connecter ma banque** et laisse-toi guider. Pour désinstaller : comme n'importe quelle appli (Paramètres > Applications sous Windows, corbeille sous macOS). Tes données restent, sauf si tu supprimes leur dossier.

---

## Mises à jour automatiques et signées

Au lancement, puis toutes les 6 heures, Budget perso regarde s'il existe une nouvelle version dans les [releases](https://github.com/Azybal/budget-perso/releases) de ce dépôt.

1. Il télécharge la nouvelle version et sa **signature Ed25519** (format minisign).
2. Il la vérifie avec la clé publique intégrée à l'appli. La clé privée ne quitte jamais l'ordinateur de l'auteur : les appli fabriquées sur GitHub sont signées ensuite chez lui, et une version modifiée, ou publiée par quelqu'un d'autre, est refusée.
3. Le numéro de version fait partie de la signature : impossible de te faire revenir à une ancienne version.
4. Il l'installe, puis te propose de redémarrer (sous Windows, l'installation se fait au redémarrage).

Tes données ne sont jamais touchées par une mise à jour.

---

## Contenu de ce dépôt

| Dossier | Contenu |
|---|---|
| [`nouvelle-appli/`](nouvelle-appli) | L'appli actuelle : fenêtre Tauri (`appli/`), moteur en Rust (`moteur/`), module de connexion bancaire (`banque/`), interface (`page/`). Fabriquée par GitHub pour Windows, macOS et Linux ([fabrication](.github/workflows/fabrication.yml)). |
| [`programme/`](programme), [`installateurs/`](installateurs) | L'ancienne version en Python (jusqu'à la version 5). |

Pour installer, utilise plutôt les fichiers prêts à l'emploi de la [dernière version](https://github.com/Azybal/budget-perso/releases/latest).

---

## Comment ça marche

```
┌─────────────────────────── ton ordinateur ───────────────────────────┐
│                                                                      │
│  Appli Budget perso (Tauri)                                          │
│   ├─ interface HTML/CSS, fenêtre privée                              │
│   ├─ moteur en Rust ── base SQLite (tes données)                     │
│   │   calculs : prévisionnel, budget, abonnements, crédits           │
│   └─ module bancaire (Woob) ◀──(en mémoire)── trousseau du système ──┼──▶ site de ta banque
│                                                                      │
└──────────────────────────────────────────────────────────────────────┘
```

- **Moteur** : Rust et SQLite. Il catégorise les opérations, reconnaît les marchands, suit les abonnements et les crédits, et calcule le prévisionnel.
- **Synchronisation** : un processus séparé reçoit les identifiants en mémoire, par un canal privé, se connecte à la banque avec Woob et renvoie comptes et opérations ; le moteur les enregistre (sans doublons).
- **Interface** : une page HTML/CSS/JS affichée dans la fenêtre native du système (WebView2 sous Windows, WebKit sous macOS et Linux), servie de l'intérieur de l'appli, sans réseau.
- **Mises à jour** : releases GitHub signées en Ed25519, vérifiées par l'appli avant installation.

---

## Questions fréquentes

**Est-ce que l'auteur peut voir mes comptes ?**
Non. Il n'y a aucun serveur : le logiciel tourne entièrement sur ton ordinateur, et rien n'est envoyé ailleurs qu'à ta banque.

**Que se passe-t-il si je perds mon ordinateur ?**
Tes identifiants sont protégés par ta session (trousseau du système). Pour protéger aussi tes données, active le chiffrement du disque : BitLocker, FileVault ou LUKS.

**Ma banque a changé son site et la synchronisation ne marche plus.**
Le module de connexion de ta banque se met à jour tout seul quand il est corrigé. En attendant, tu peux importer un relevé CSV ou OFX.

**Comment désinstaller ?**
Comme n'importe quelle appli. Avant, déconnecte tes banques dans Paramètres > Banques pour effacer tes identifiants du trousseau.
