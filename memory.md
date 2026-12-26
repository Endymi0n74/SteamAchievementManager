# memory.md — Steam Achievement Manager (fork SAM)

Mémoire du fork : historique, décisions structurantes, leçons apprises. À lire en
complément de [`README.md`](README.md) (anglais) et [`README.fr.md`](README.fr.md).

## En bref

- **Quoi** : fork de [`gibbed/SteamAchievementManager`](https://github.com/gibbed/SteamAchievementManager)
  — SAM, outil Windows (.NET Framework 4.8, **x86**) qui gère les succès et statistiques
  Steam via le client local.
- **Chemin** : `D:\Codex\SteamAchievementManager` — remotes : `origin` = **amont (jamais
  poussé)**, `fork` = `https://github.com/Endymi0n74/SteamAchievementManager` (tout y est
  poussé ; **3 PR ouvertes sur l'amont** : **#643** build + correctifs, **#644** tests
  xunit, **#645** auto-update — ouvertes le 2026-10-09, préparées par Kumo, agent de
  vibecoding OpenCode, avec Endymi0n74 ; aucun suivi demandé).
- **Statut** : ⏸ **Clos le 2026-10-09** — sujet terminé pour l'instant, à **ne pas
  mélanger** avec les deux autres sujets du workspace : `D:\Codex\tsbak-gui` (**task-gui**)
  et l'outillage **REA** (`D:\Codex\tools\memory.md`). Aucune dépendance ni logique
  commune ; ne pas rouvrir sans demande explicite.
- **Dernière version** : **8.0.1** (2026-12-26) — release GitHub `v8.0.1`, C# uniquement
  (`SteamAchievementManager-8.0.1.zip` + `.zip.sha256`, SHA-256 `954c2050…`), tag
  `v8.0.1` = `4d24755`. Releases précédentes : `7.1.0` (2026-10-09, tag `master` =
  `455a0cd`) et `v8.0` (2026-11-01, retirée : archive incomplète, assets supprimés le
  2026-12-26). Amont : 7.0.x.
- **Grande nouveauté** : **mise à jour automatique** (`SAM.Picker/UpdateChecker.cs`) —
  contrôle silencieux au démarrage + bouton « Check for updates », vérification SHA-256
  avant extraction, helper PowerShell d'installation, relance automatique.
- **Tests** : `SAM.Game.Tests` (xunit, net48, x86) — **78 tests**, `dotnet test SAM.sln -c Release`.
- **État** : fork **C# uniquement** (portage Rust supprimé le 2026-12-26) ; release
  `v8.0.1` publiée (archive C# complète, 11 fichiers), CI GitHub Actions C# verte.

## Dates clés

- **2026-10-08** — Correctifs de stabilité et de logique : build `dotnet` sans
  contournement MSBuild, robustesse du schéma (clés dupliquées, types inconnus) et des
  éditeurs, contraintes de statistiques du schéma (#380/#432), API/picker et courses
  d'exécution (liste, logos, recherche), résultat d'enregistrement par callback
  `UserStatsStored` (#405/#458/#429/#599), tri des succès (#495), langue d'affichage
  (#531), round-trip des valeurs de stats + drapeaux `AverageRate`, **projet de tests
  `SAM.Game.Tests`** (68 tests à la fin de la journée).
- **2026-10-09 (matin)** — **Auto-update** : `UpdateChecker.cs`, bouton dans le
  `Designer`, câblage `GamePicker`, `InternalsVisibleTo` + 17 tests, titres de fenêtres
  dérivés de la version d'assembly, bump **7.0.0 → 7.1.0** (3 `.csproj`).
- **2026-10-09** — Trois diagnostics ajoutés (commit `ecf2787`) : raison détaillée du
  schéma manquant (`DescribeSchemaFailure`, #593/#594/#625), téléchargeur d'icônes avec
  TLS 1.2 + proxy authentifié dans `SAM.Game` (#466), avertissement si `_Games.Count > 5000`
  (#468/#410/#581/#592).
- **2026-10-09** — **Release 7.1.0 publiée** (zip 219 459 o, SHA-256
  `F623AC123AFA3CDDC00F93AC25215D072612EFAC16E314D5EB5AD44E407E4A07`), notes de release
  rédigées, **test E2E de l'auto-update** : vieux client 7.0.0 → dialogue →
  téléchargement → SHA-256 vérifié → extraction → relance en 7.1.0, hash du fichier
  installé identique à celui du zip publié.
- **2026-10-09 (correctif de dernière minute)** — `455a0cd` : la vérification de la
  release a révélé un **bug de mon propre commit** — `SelectedItems` interrogeable en mode
  virtuel → `RefreshGames` plantait après le compteur, laissant un dialogue d'erreur à
  chaque démarrage, les boutons « Refresh Games »/« Add Game » désactivés et **l'avertissement
  > 5000 jeux jamais affiché**. Corrigé, tout re-testé, zip **et tag refaits**.

- **2026-12-25** — Branche `chore/dead-code-cleanup` : nettoyage du code mort C# (24 fichiers,
  +17/−727, 78 tests verts ; toujours non commité) et portage Rust dans `rust/` (workspace
  cargo x86 : `sam-core`, `sam-picker`, `sam-game` ; poussé sur `fork/master` le 2026-12-26).
  Téléchargements Rust via WinHTTP : TLS schannel, proxy système (PAC/WPAD), Negotiate/NTLM
  (proxy seulement) avec les identifiants réseau Windows, Basic si le proxy d'environnement
  porte un utilisateur/mot de passe ; limite : proxy Basic sans mot de passe et SOCKS non
  gérés.
- **2026-12-25 (soir)** — Test E2E du portage Rust avec Steam (`E:\jeux\steam`) : picker egui
  (6765 jeux, logos, filtre Junk + recherche → Spacewar, double-clic → SAM.Game), manager
  Spacewar (5 succès, 6 stats). Aller-retour succès + stat sur l'app 1459560 (déverrouillé →
  relu par un process neuf → verrouillé ; stat 0 → 42 → 0), état final identique à l'initial ;
  Spacewar : tous les succès restent débloqués, `ACH_TRAVEL_FAR_ACCUM` ré-horodaté au 25/12
  23:44. Bug trouvé et corrigé : un texte de stat invalide perdait son message « Invalid
  value » (egui signale `lost_focus` deux frames de suite) → `commit_stat_row` ne relâche
  plus l'erreur, 74 tests. Auto-update : 8.0.0 → « up to date » ; vieux build 7.0.0 →
  téléchargement v8.0, SHA-256 OK, extraction, relance. Défaut trouvé : le zip publié v8.0
  ne contenait que SAM.Game.exe + SAM.Picker.exe (C#) → relance en `FileNotFoundException`
  (SAM.API). Zip local reconstruit depuis `upload\` (exes + SAM.API.dll + System.*.dll +
  `.config` + LICENSE.txt, 11 fichiers, SHA-256 `a0452ded…`) et vérifié (extraction propre →
  le picker C# démarre) ; asset GitHub à re-téléverser.
- **2026-12-26** — CI GitHub Actions (`.github/workflows/ci.yml`) : job C#
  (SDK 10, `dotnet restore`/`build`/`test` Release x86 net48, 78 tests) et job Rust
  (`i686-pc-windows-msvc` via `rust/.cargo/config.toml` : `cargo fmt --check`, clippy
  `-D warnings`, tests, build release), sur push (toutes branches), PR et déclenchement
  manuel. `checkout@v7`, `setup-dotnet@v6`, `rust-toolchain@stable`, `rust-cache@v2`.
  Commandes rejouées localement (SDK 10.0.400, Rust 1.100.1) : tout passe ; `actionlint`
  propre. Poussée sur `fork/master` (commit `cc239e0`) : run 51865142213 vert — C# en 47 s,
  Rust en 6 min 37 s.
- **2026-12-26 (suite)** — Script de release Rust `rust/release.ps1` (poussé sur
  `fork/master`) : lance `build.ps1`, lit la version dans `[workspace.package]` de
  `rust/Cargo.toml`, puis écrit
  `rust/dist/SteamAchievementManager-<version>.zip` (SAM.Picker.exe + SAM.Game.exe à la
  racine) et `SteamAchievementManager-<version>.zip.sha256` (`<sha256 minuscule>  <nom du
  zip>`, sans saut de ligne, format de l'asset C#). Testé : archive relue (2 entrées, hash
  `sha256sum` identique), `.sha256` lu par la règle de `extract_checksum`, et
  `UPDATER_SCRIPT` de `update.rs` appliqué sur un dossier temporaire : hash accepté, exes
  extraits identiques à `dist/`, dossier de mise à jour supprimé (relance sautée avec un
  exe factice ; la relance réelle est validée par l'E2E auto-update).
- **2026-12-26 (soir)** — Commit `cc239e0` sur `master` : CI + portage Rust (`rust/`, dont
  `release.ps1`) + `memory.md` ; poussé sur `fork/master` ; run GitHub Actions 51865142213
  vert : C# (net48, x86) et Rust (i686-pc-windows-msvc) OK. Restent non commités : le
  nettoyage C# (`chore/dead-code-cleanup`), les zip/sha C# reconstruits ; l'asset v8.0
  GitHub reste à re-téléverser.

- **2026-12-26 (doc)** — `README.md` et `README.fr.md` documentent le portage Rust
  (`rust/` : workspace `sam-core`/`sam-picker`/`sam-game`, cible 32 bits, prérequis,
  tests) et les scripts `rust/build.ps1` (exes dans `rust/dist/`) et `rust/release.ps1`
  (zip + `.zip.sha256` dans `rust/dist/`, format des assets de release, tag = version
  Cargo) ; section Tests : `cargo test --workspace` et CI.

- **2026-12-26 (version 8.0.1)** — Version passée à **8.0.1** pour distinguer les builds
  corrigés de la release `v8.0` (asset incomplet) : `<Version>`/`AssemblyVersion`/
  `FileVersion` des 3 `.csproj`, `[workspace.package] version` de `rust/Cargo.toml`,
  `rust/Cargo.lock` (`sam-core`/`sam-game`/`sam-picker`), test `current_version_is_sane`
  (`8.0.1`), README.md/README.fr.md (release actuelle, nouveautés, téléchargement,
  exemples de zip et de tag). Vérifié : build C# Release + 78 tests, exes
  `8.0.1.0`/`8.0.1+51abe65` ; Rust fmt, clippy `-D warnings`, 74 tests (+1 ignoré),
  `rust/release.ps1`. Assets 8.0.1 reconstruits : C# `SteamAchievementManager-8.0.1.zip`
  (11 fichiers, SHA-256 `fd1d46a8…`) + `.sha256` à la racine (remplacent les fichiers
  8.0 suivis) ; Rust `rust/dist/SteamAchievementManager-8.0.1.zip` (2 exes, SHA-256
  `80db2032…`) + `.sha256`. Rien commité ni publié.

- **2026-12-26 (C# seulement)** — Décision : le fork reste sur le **C#** pour les
  prochaines versions ; le portage Rust est supprimé (`rust/` retiré, job Rust de la CI
  retiré, sections Rust des READMEs retirées). Mesures 8.0.1 avec Steam lancé (6
  lancements) : C# 211 Ko zippé / 539 Ko décompressé / ~70 Mo de working set / ~232 ms
  pour ouvrir la fenêtre ; Rust 6,08 Mo / 13,0 Mo / ~106 Mo / ~115 ms → C# ~25× plus
  léger sur disque, ~1,5× en mémoire, ~0,1 s plus lent à ouvrir. Commits poussés sur
  `fork/master` : `b4e0083` (nettoyage C#), `52bd12a` (8.0.1 + retrait Rust +
  CI/documentation), `4d24755` (archive + `.sha256`, SHA-256 `954c2050…`) ; CI run
  51915685651 verte (C# 53 s) ; release GitHub `v8.0.1` (« SAM v8.0.1 », tag `4d24755`)
  publiée avec `SteamAchievementManager-8.0.1.zip` (216 000 o, 11 fichiers,
  ProductVersion `8.0.1+52bd12a`) + `.sha256` ; assets re-téléchargés : hash identique.

- **2026-12-26 (script release)** — `release.ps1` à la racine : `dotnet build SAM.sln -c
  Release`, lit `<Version>` dans `SAM.Picker\SAM.Picker.csproj` (vérifiée dans
  `SAM.Game` et `SAM.API`), embarque `LICENSE.txt` + `upload\*.exe`, `*.dll`, `*.config`
  (hors `.pdb`) dans `SteamAchievementManager-<version>.zip` (11 fichiers à plat, via
  `.tmp`), puis écrit `<zip>.sha256` (hash minuscule, deux espaces, nom, sans saut de
  ligne) ; `-OutputDirectory` pour écrire ailleurs. Testé : 11 entrées identiques à
  `upload\`/`LICENSE.txt`, `sha256sum -c` OK, même hash avec `-OutputDirectory` ; assets
  publiés 8.0.1 restaurés après le test. README.md/README.fr.md et AGENTS.md mis à
  jour ; non commité.

- **2026-12-26 (v8.0 retirée)** — Pour éviter tout téléchargement de l'archive
  incomplète de `v8.0` : suppression des deux assets (`SteamAchievementManager-8.0.zip`
  56 579 o et `.sha256`) via `gh release delete-asset`, titre « SAM v8.0 (withdrawn) »
  et corps remplacé par une note renvoyant vers `v8.0.1` ; release et tag `v8.0`
  conservés pour l'historique. Vérifié : plus aucun asset sur `v8.0`, ancienne URL
  d'asset en 404, `v8.0.1` toujours « Latest » avec ses deux assets intacts.

- **2026-12-26 (E2E auto-update 7.1.0 → v8.0.1)** — Rejeu réel depuis l'archive publiée
  `7.1.0` (12 fichiers, exe `7.1.0.0`) installée dans `D:\codex\tmp` : dialogue « Update
  available » (« A new version is available: v8.0.1 (you are running 7.1.0) »), clic Oui
  (`BM_CLICK` IDYES), téléchargement des assets de la release `v8.0.1`, vérification
  SHA-256, sortie du picker (code 0), extraction par le helper PowerShell puis relance en
  « Steam Achievement Manager 8.0.1 | Pick a game... Any game... » (`FileVersion
  8.0.1.0`, `ProductVersion 8.0.1+52bd12a`), aucun dialogue après le contrôle
  silencieux ; les 11 fichiers correspondent octet pour octet à l'archive officielle
  8.0.1 (`git-log.txt` de 7.1.0 reste en place). Seul résidu : le dossier `sam-update-*`
  du helper 7.1.0 (il ne supprime que `update.zip`) ; le helper 8.0.1, extrait de
  `UpdateChecker.cs` et lancé avec les mêmes arguments, supprime tout le dossier et
  relance en 8.0.1. Aucun correctif nécessaire.

- **2026-12-26 (E2E refus d'une mise à jour altérée)** — Rejeu réel du parcours
  d'auto-update avec l'API GitHub redirigée vers un serveur local (copie de test de
  `SAM.Picker.exe` où seule la chaîne d'URL est remplacée à longueur égale, release
  factice `v8.0.2`) : (1) 7.1.0 + archive 8.0.1 avec un octet modifié → dialogue
  « Update » : « Could not install the update. (Checksum mismatch (<calculé> !=
  <publié>): the download was corrupted and the update was not applied.) », dossier
  intact (12 fichiers, SHA-256 inchangés), aucun helper lancé, aucun dossier
  `sam-update-*` restant ; (2) 7.1.0 + `.sha256` altéré → même refus ; (3) 7.1.0 +
  `.sha256` malformé → « The published checksum is missing or malformed; the update was
  not applied. » ; (4) copie de test du picker 8.0.1 publié + archive altérée → même
  refus, 11 fichiers intacts. Aucun correctif nécessaire.

- **2026-12-26 (E2E maj avec SAM.Game ouvert)** — Rejeu réel 7.1.0 → `v8.0.1`
  avec `SAM.Game.exe 480` (Spacewar, 7.1.0, fenêtre « Steam Achievement Manager 7.1.0
  | Spacewar ») ouvert pendant le téléchargement : dialogue « Update available »,
  clic Oui, le picker sort (code 0), le helper caché (`powershell.exe` avec `-File
  …\sam-update-…\apply-update.ps1 -Zip … -Hash 954c2050…`, pid enfant du picker) reste
  en attente tant que `SAM.Game` tourne. Contrôlé toutes les 2 s pendant 10 s : helper
  présent 5/5, dossier inchangé (12 fichiers, SHA-256 identiques), `update.zip` et
  `apply-update.ps1` toujours dans le dossier temp, aucun `SAM.Picker` relancé. Après
  fermeture de `SAM.Game` : nouveau picker `FileVersion 8.0.1.0` lancé 0,23 s plus tard,
  titre « Steam Achievement Manager 8.0.1 | Pick a game... Any game... », 11 fichiers
  identiques à l'archive officielle 8.0.1 (`git-log.txt` de 7.1.0 reste), aucun dialogue
  après 10 s ; résidu attendu du helper 7.1.0 : dossier `sam-update-*` avec
  `apply-update.ps1` seul (supprimé ensuite). Aucun correctif nécessaire.

- **2026-12-26 (E2E abandon du helper après 3 min)** — Rejeu réel 7.1.0 → `v8.0.1`
  avec `SAM.Game.exe 480` (Spacewar, 7.1.0, fenêtre « Steam Achievement Manager 7.1.0
  | Spacewar ») laissé ouvert pendant toute l'attente : dialogue « Update available »
  (boutons Oui/Non), clic Oui à 12:10:30, le picker sort (code 0) 0,99 s plus tard, le
  helper caché (`powershell.exe` pid 57424, enfant du picker, `-File
  …\sam-update-…\apply-update.ps1 -Zip … -Target D:\codex\tmp\gate\app710 -Executable
  SAM.Picker.exe -Hash 954c2050…`) est créé 0,89 s après le clic. Relevés toutes les
  ~15 s : helper présent 12/12, dossier inchangé (12 fichiers, SHA-256 identiques),
  `update.zip` (216 000 o) et `apply-update.ps1` dans le dossier temp, aucun
  `SAM.Picker`. À 12:13:33,051 (181,78 s après la création du helper, 182,68 s après
  le clic), dialogue titre « Steam Achievement Manager - update failed » : « SAM is
  still running, so the update was not applied. Close it and try again. » (bouton OK),
  possédé par le pid du helper ; dossier toujours intact (12/12), aucun picker. Clic
  OK : helper sorti 0,11 s plus tard ; 10 s après (SAM.Game encore ouvert) puis 10 s
  après fermeture de `SAM.Game` : aucun picker relancé, les 12 fichiers identiques à
  l'archive 7.1.0. Résidu attendu : dossier `sam-update-*` avec `update.zip` +
  `apply-update.ps1` (le helper s'arrête avant le nettoyage). GATE RESULT: PASS.
  Aucun correctif nécessaire.

- **2026-12-26 (E2E abandon du helper après 3 min, helper 8.0.1)** — Rejeu réel
  8.0.1 → `v8.0.2` factice : copie de test du `SAM.Picker.exe` 8.0.1 publié (archive
  officielle, 11 fichiers, extraite dans `D:\codex\tmp\gate801\app801`) où seule la
  chaîne d'URL de l'API est remplacée à longueur égale (79 car.) par un serveur local
  (`http://127.0.0.1:8123/…`, release `v8.0.2` servant l'archive 8.0.1 officielle et
  son `.sha256`), `SAM.Game.exe 480` (8.0.1, fenêtre « Steam Achievement Manager 8.0.1
  | Spacewar ») laissé ouvert pendant toute l'attente : dialogue « Update available »
  (« A new version is available: v8.0.2 (you are running 8.0.1) », boutons Oui/Non),
  clic Oui à 16:25:00,754, le picker sort (code 0) 0,07 s plus tard, le helper caché
  (`powershell.exe` pid 13368, créé 0,02 s après le clic et détecté à +0,46 s,
  `-File …\sam-update-…\apply-update.ps1 -Zip … -Target D:\codex\tmp\gate801\app801
  -Executable SAM.Picker.exe -Hash 954c2050…`) laisse `apply-update.ps1` (3504 o,
  identique octet pour octet à `UpdaterScript` de `UpdateChecker.cs` 8.0.1) et
  `update.zip` (216 000 o) dans le dossier temp (`%TEMP%` = `D:\codex\tmp\gate801\temp`).
  Relevés toutes les ~15 s : helper présent 12/12, dossier inchangé (11 fichiers,
  SHA-256 identiques), aucun `SAM.Picker`. À 16:28:02,216 (181,44 s après la
  création du helper, 181,46 s après le clic), dialogue titre « Steam Achievement
  Manager - update failed » : « SAM is still running, so the update was not applied.
  Close it and try again. » (bouton OK), possédé par le pid du helper ; dossier
  toujours intact (11/11), aucun picker. Clic OK : helper sorti 0,12 s plus tard ;
  10 s après (SAM.Game encore ouvert) puis 10 s après fermeture de `SAM.Game` : aucun
  picker relancé, 11 fichiers identiques au relevé initial (10 identiques à l'archive
  officielle 8.0.1, `SAM.Picker.exe` = copie patchée). Résidu attendu : dossier
  `sam-update-*` avec `apply-update.ps1` + `update.zip` (le helper s'arrête avant le
  nettoyage). GATE RESULT: PASS. Aucun correctif nécessaire.

## Décisions structurantes (ne pas rouvrir sans raison)

- **Pas de PR sur l'amont.** Tout passe par le fork et ses releases ; `origin` ne reçoit
  jamais rien.
- **C# uniquement** (2026-12-26) : le portage Rust (`rust/`, supprimé) est abandonné ;
  les prochaines versions restent en C# (.NET Framework 4.8, x86). Raison : bien plus
  léger sur disque et en mémoire, pour ~0,1 s d'ouverture en plus.
- **Numérotation du fork** : `7.1.0` = « 7.0.x + les changements du fork ». Les titres de
  fenêtre dérivent de `UpdateChecker.CurrentVersion` (plus de « 7.0 » codé en dur).
- **Convention de release** reprise d'amont : tag `X.Y.Z`, nom de release `X.Y.Z`, assets
  `SteamAchievementManager-X.Y.Z.zip` + `.zip.sha256`. Le `.sha256 est obligatoire : c'est
  ce que l'auto-update vérifie.
- **Auto-update** : contrôle silencieux à l'affichage (tout échec est ignoré sauf clic sur
  le bouton), `ReleaseRepository = "Endymi0n74/SteamAchievementManager"`, téléchargement
  des deux assets depuis la release, vérification SHA-256, script PowerShell qui attend la
  sortie de `SAM.Picker`/`SAM.Game`, refuse le zip-slip, relance l'outil.
- **Solution x86 uniquement** : `SAM.sln` ne garde que les configurations x86 (le jeu
  parle au client Steam 32 bits). Un `dotnet sln add` injecte `Any CPU`/x64 et **casse le
  build** — éditer le `.sln` à la main si besoin.
- **Tests x86** : `SAM.Game.Tests` référencé avec `AdditionalProperties="Platform=x86"` +
  `InternalsVisibleTo` depuis `SAM.Game` **et** `SAM.Picker`.
- **Sécurité** : jamais de mot de passe ni de secret journalisé ni sérialisé ; pas de
  `Debug` dérivé sur les types qui touchent un secret.
- **Choix écartés (ne pas re-proposer sans nouvel élément)** :
  - pas de wrapper `UpdateAvgRateStat` (risque de corrompre la moyenne côté Steam) —
    juste un drapeau `AverageRate` + message ;
  - pas de `SetDllDirectory("a;b")` (comportement non garanti) ;
  - #439 : indéterminé sans repro ;
  - #609 favoris : déjà couvert par la PR amont #613 ;
  - vtable `ISteamUserStats013` **verrouillée par commentaire** : ne pas réordonner les
    entrées.

## Leçons apprises

- **`ListView.SelectedItems` lève une `InvalidOperationException` en mode virtuel**
  (`VirtualMode = true`) : à remplacer par une décision portée par l'appelant
  (`RefreshGames(selectFirst:)`). `Items[0].Selected = true` et `SelectedIndices`
  fonctionnent, eux.
- **Les dialogues modaux sont invisibles dans une capture `PrintWindow` de la fenêtre
  principale** : toujours énumérer les fenêtres top-level du processus (classe `#32770`)
  avant de conclure « pas d'erreur ». C'est comme ça que le bug ci-dessus a été trouvé.
- **Lire l'UI** : les `ToolStripStatusLabel` n'ont pas de `HWND` — passer par UI Automation
  (`ControlType.Text`, nom de l'élément) plutôt que par `AutomationId` (introuvable).
- **Un binaire x86 ne se charge pas dans PowerShell 64 bits** (`BadImageFormatException`) :
  pour dissésembler, utiliser `%SystemRoot%\SysWOW64\WindowsPowerShell\v1.0\powershell.exe`.
  Les chaînes UTF-16 de l'assembly sont à des offsets parfois impairs : une recherche de
  sous-chaîne dans les octets prouve peu, préférer la lecture des IL.
- **`gh` sous PowerShell** : les expressions `--jq` complexes échouent (« accepts 1 arg(s) »)
  → `Invoke-RestMethod` / `ConvertFrom-Json`, ou `--jq` simple.
- **`gh release create --target <sha>` renvoie « target_commitish is invalid »** : passer
  un nom de branche (`--target master`), pas un SHA. Pour re-taguer : `gh release delete`
  + `git push fork :refs/tags/X`, puis recréer.
- **Un hash SHA-256 différent ne prouve pas un binaire différent** : deux compilations
  identiques de la même source diffèrent (MVID/GUID PDB). Comparer un artefact à un
  artefact (zip publié ↔ fichier installé), jamais deux builds successifs.
- **Construire un « vieux client » pour un test E2E** sans toucher aux sources :
  `dotnet build SAM.Picker\SAM.Picker.csproj -c Release -p:Platform=x86 -p:Version=7.0.0
  -p:AssemblyVersion=7.0.0.0 -p:FileVersion=7.0.0.0`, copier `upload\*`, puis rebuilder
  la solution (les propriétés de ligne de commande l'emportent sur le `.csproj`).
- **Erreurs rencontrées** : `MSB3021` fichier verrouillé (SAM lancé → `Stop-Process` avant
  build), `MSB1009 SAM.sln` si la commande tourne sans `workdir`, Steam fermé = « failed to
  create pipe » (relancer `steam.exe -silent`).
- **Aucun clic synthétique sur le bureau** : captures via `PrintWindow` uniquement ; un
  `BM_CLICK` ciblé sur un dialogue (« Oui ») est acceptable pour piloter un test E2E.

## État actuel / à faire

- **Releases publiées** : `7.1.0` (2026-10-09 ; tag `455a0cd`, 68 tests, E2E auto-update
  OK) ; `v8.0` (2026-11-01) : retirée le 2026-12-26 (assets incomplets supprimés, titre
  « SAM v8.0 (withdrawn) », note renvoyant vers `v8.0.1` ; tag `v8.0` conservé) ;
  `v8.0.1` (2026-12-26, latest) : C# complet, tag `v8.0.1` = `4d24755`, SHA-256
  `954c2050…`, CI verte.
- **master (fork)** : `3c5b8dd` (2026-12-26) — `b4e0083` nettoyage C#, `52bd12a` passage
  en 8.0.1 + retrait du portage Rust + CI C# seule, `4d24755` archive 8.0.1 (tag
  `v8.0.1`), `3c5b8dd` mémoire ; `release.ps1` + READMEs + AGENTS + `memory.md`
  non commités.
- **Ouvert / facultatif** :
  - adoucir le libellé « > 5000 jeux » si la bibliothèque de la machine est légitime
    (6637 jeux remontés pendant les tests) ;
  - #439 reste indéterminé, #609 reste sur la PR amont #613 ;
  - la prochaine version = bump `<Version>` dans les 3 `.csproj`, build + tests,
    `powershell -File release.ps1` (zip + `.sha256` à la racine), `gh release create` —
    les versions précédentes sont prévenues automatiquement.
