# L’éditeur

LookinFiles édite les fichiers texte dans des onglets. Chaque onglet a son
propre mode clavier : **Notepad** (les touches habituelles du bureau),
**Emacs** ou **Vim** (voir [Mode Vim](vim.md)). Les fichiers `.org`
s’ouvrent en **Org-mode**, qui utilise les touches d’Emacs (voir
[Org-mode](org-mode.md)).

## Ouvrir un fichier

- `Enter` ou un double-clic sur un fichier de l’explorateur l’ouvre dans un
  onglet à côté de l’onglet **Aperçu**.
- `e` dans l’aperçu ouvre le fichier affiché.
- `t` (Vim) ou `C-o` (Emacs) dans l’explorateur ou l’aperçu l’ouvre dans le
  **panneau d’édition dédié** (plus bas).
- `Ctrl+Enter` dans `Ctrl+P` ou `Alt+R` ouvre le fichier choisi dans un
  onglet (voir [la recherche](search.md)).
- `lookinfiles chemin/du/fichier` ouvre le fichier dans le panneau
  d’édition dédié.

Un fichier déjà ouvert ne s’ouvre pas deux fois : son onglet est affiché.

### Nouveaux onglets

Le bouton **+** au bout à droite d’une barre d’onglets (celle du panneau
d’aperçu et celle de chaque groupe d’édition) ouvre un nouvel onglet dans
ce groupe :

- **Applications** : un onglet qui liste ce qu’un onglet peut contenir.
  Tapez pour filtrer la liste, déplacez-vous avec `Haut` / `Bas`
  (`Page préc.` / `Page suiv.` de cinq en cinq), et appuyez sur `Entrée` ou
  cliquez sur une application : elle s’ouvre à la place de l’onglet
  Applications. `Esc`, `Ctrl+W` ou un clic du milieu sur l’onglet le
  ferme. Chaque espace de travail garde le sien ; il n’est pas gardé avec
  la session.
- **Éditeur** : un onglet d’édition vide « Sans-titre-N » dans le mode
  global (voir [Choisir le mode d’un onglet](#choisir-le-mode-dun-onglet)).
- **Terminal** : un shell dans un nouvel onglet (VTE est nécessaire).

Les applications :

- **Navigateur web** : un onglet de navigateur vide, la barre d’adresse
  active (WebKitGTK 6.0 est nécessaire, ou WebView2 sous Windows, comme
  pour `Ctrl+Shift+B`).
- **Notebook Jupyter** : un notebook avec une cellule de code vide, gardé en
  mémoire jusqu’à ce que vous l’enregistriez : `Ctrl+S` demande un nom de
  fichier (depuis le dossier de l’explorateur, `.ipynb` ajouté). Le fermer
  ou quitter avec des modifications propose d’abord de les enregistrer ;
  son noyau démarre dans le dossier de l’explorateur.
- **Canvas** : une nouvelle note Canvas « Sans-titre-N » dans le carnet
  sélectionné dans la vue Notes, sinon le premier (voir [notes](notes.md)).
- **Org-mode**, **Vim**, **Emacs**, **Notepad** : un onglet d’édition vide
  « Sans-titre-N » dans ce mode. Enregistrez-le avec l’« Enregistrer sous »
  du mode (Notepad `Ctrl+S`, Emacs et Org-mode `C-x C-s` ou `C-x C-w`, Vim
  `:w nom`) ; le fermer avec des modifications demande d’abord. Un onglet
  d’édition vide ouvert par **Éditeur** s’enregistre de la même façon.
- **Markdown** : un onglet d’édition vide « Sans-titre-N.md » dans le mode
  global, coloré comme du Markdown, ses titres dans la tagbar ;
  il s’enregistre de la même façon.

Une puce (●) dans le titre de l’onglet signale des modifications non
enregistrées. Fermer un onglet ou quitter avec des modifications non
enregistrées demande d’abord. Seules les [notes](notes.md) s’enregistrent
toutes seules.

### Notebooks Jupyter

Un notebook Jupyter (`.ipynb`) s’ouvre plutôt dans un **onglet notebook** :
un cadre par cellule, avec son type (**Code**, **Markdown** ou **Brut**, à
changer dans son menu), sa source colorée dans le langage du noyau ou en
Markdown et, sous une cellule de code, ses sorties (texte, erreurs, images,
formules, Markdown et HTML). Les sorties HTML s’affichent comme dans
JupyterLab quand elles n’ont pas besoin d’un navigateur : un DataFrame pandas
(ou un Styler, un tableau HTML) en grille de cellules, les noms de colonnes
et l’index en gras, les lignes alternées, un tableau large défilant de côté
(`Shift`+molette), 200 lignes au plus (les autres comptées dessous) ; le texte
autour d’un tableau (la forme `5 rows × 3 columns`) est rendu. Une sortie
interactive qui exécute des scripts (Plotly, Bokeh, widgets) montre son texte
brut à la place. Les cellules Markdown s’affichent rendues (titres, listes,
tableaux, images, code, formules TeX en `$...$` et `$$...$$`) : `Enter` ou un double-clic en édite la source, et exécuter la cellule
(`Ctrl+Enter`, `Shift+Enter`, **Tout exécuter**) la rend à nouveau. Une
cellule Markdown nouvelle ou vide reste en source.

- `Shift+Enter` exécute la cellule et passe à la suivante, `Ctrl+Enter`
  l’exécute ; le bouton qui suit celui d’exécution d’une cellule de code
  l’exécute avec toutes les cellules suivantes. Les cellules s’exécutent dans le noyau Jupyter du notebook,
  démarré à la première exécution dans le dossier du notebook et arrêté
  avec l’onglet : Python 3 avec `jupyter_client` et le noyau (`ipykernel`
  pour Python) doivent être installés
  (l’[onglet Diagnostics](lookinfiles:diagnostics#jupyter) les vérifie). L’environnement virtuel du projet
  du notebook sert sans avoir à l’activer : le premier dossier `.venv`,
  `venv` ou `env` trouvé du dossier du notebook jusqu’au haut de son dépôt
  Git (ou votre dossier personnel) exécute le noyau quand Jupyter y est
  installé (`pip install ipykernel` dedans), comme s’il était activé :
  `!pip` et les commandes des cellules sont aussi celles de
  l’environnement. La question est posée une fois par environnement, car son
  Python est un programme du projet ; sans lui, le Python du système exécute
  les cellules. Un notebook d’une machine distante
  connectée s’exécute sur cette machine (par SSH, dans son dossier là-bas ;
  la barre d’état indique `sur <machine>`) : son environnement virtuel
  là-bas sert de la même façon ; sans lui, Python et Jupyter doivent y être
  installés, dans le `PATH` d’une commande SSH non interactive. Le menu
  liste les noyaux du Python utilisé ; sa dernière entrée, **Interpréteur
  Python…**, fixe le Python des notebooks du dossier et de ses
  sous-dossiers (un Python de conda ou de pyenv, un environnement virtuel
  rangé ailleurs ; un chemin de la machine pour un notebook distant, `~/`
  pour son dossier personnel), gardé dans `jupyter.ini` ; laissez-le vide
  pour le retrouver comme ci-dessus. Pour un notebook local, des
  suggestions s’affichent sous le champ pendant la saisie (ou avec
  `Ctrl+Space`) : les dossiers et programmes du chemin tapé, les Python
  d’abord, puis les Python trouvés (l’environnement virtuel du projet,
  pyenv, conda, uv, le `PATH`) ; `Down` / `Up` en choisissent un, `Tab`
  complète avec lui (un dossier : liste son contenu), `Enter` le prend,
  `Escape` les cache. La barre d’état nomme le Python du
  noyau en cours après son état, `Noyau inactif (projet/.venv)` (son
  environnement, sinon son chemin ; le chemin complet dans l’infobulle). Le bouton du noyau dans la barre
  porte le nom du noyau du notebook, la barre d’état sous les cellules son
  état ; son menu liste les noyaux installés : en choisir un
  arrête le noyau en cours, l’enregistre dans le notebook et le démarre.
  **Tout exécuter** et les boutons
  d’arrêt et de redémarrage de la barre exécutent toutes les cellules,
  interrompent et redémarrent le noyau ; quand le code demande une ligne
  (`input()`), tapez-la dans la ligne sous la barre.
  L’en-tête d’une cellule de code montre comment s’est passée sa dernière
  exécution depuis l’ouverture de l’onglet, par la couleur de son prompt et
  la durée qui suit : *en attente* (gris) quand une autre cellule passe
  avant, `● 3.2s` (ambre) qui défile pendant qu’elle tourne, `✓ 1.4s` (vert)
  une fois terminée, `✗ 0.3s` (rouge) après une erreur, une interruption ou
  un noyau arrêté. Une cellule sautée après une erreur n’affiche pas de
  durée.
- `Tab` après un mot dans une cellule de code (ou `Ctrl+Space`) le complète
  par le kernel lancé, comme dans JupyterLab : noms, attributs (`df.gro` →
  `df.groupby`), mots-clés, chemins. Un seul résultat est inséré aussitôt ;
  plusieurs s’affichent dans une liste sous le mot, avec leur genre (`fn`,
  `cls`, `mod`, `var`...), filtrée à la frappe : `Up` / `Down` choisissent,
  `Enter` ou `Tab` insère, `Esc` masque. `Tab` en début de ligne ou après
  une espace indente. Le kernel doit être lancé (exécutez d’abord une
  cellule) ; pendant qu’il exécute une cellule, la liste vient une fois la
  cellule terminée.
- `Ctrl+Up` / `Ctrl+Down` passent à la cellule précédente / suivante,
  `Alt+Up` / `Alt+Down` déplacent la cellule, `Alt+Enter` /
  `Alt+Shift+Enter` insèrent une cellule de code en dessous / au-dessus, `Alt+Delete` supprime la cellule
  (**Annuler** dans la barre la remet). Les boutons de
  chaque cellule font de même.
- `Ctrl+Shift+Up` / `Ctrl+Shift+Down`, ou `Shift`+clic sur l’en-tête
  d’une cellule, sélectionnent plusieurs cellules qui se suivent (leurs
  en-têtes en surbrillance, leur nombre dans la barre d’état) ; déplacer,
  supprimer, exécuter et le type de cellule s’appliquent alors à toutes,
  par les touches ou par les boutons d’une cellule sélectionnée. `Esc`,
  `Ctrl+Up` / `Ctrl+Down` ou passer à une autre cellule abandonnent la
  sélection. Un clic sur l’en-tête d’une cellule y va. **Scinder la cellule**, dans le menu du clic
  droit sur le source d'une cellule, la coupe au curseur (ou avant et après
  la sélection), comme dans JupyterLab : les sorties restent avec la
  dernière partie.
- `Ctrl+Shift+C` / `Ctrl+Shift+X` copient / coupent la cellule (les
  cellules sélectionnées), `Ctrl+Shift+V` colle les cellules copiées en
  dessous (depuis n’importe quel onglet notebook, sorties comprises ; les
  cellules collées sont sélectionnées). `Ctrl+Shift+M` fusionne les
  cellules sélectionnées dans la première, ou la cellule avec la suivante,
  comme dans JupyterLab : leurs sources jointes par une ligne vide, le type
  de la première, les sorties abandonnées. **Annuler** dans la barre remet
  les cellules supprimées, coupées ou fusionnées en dernier.
- Un clic droit sur l’en-tête d’une cellule, son en-tête `Out` ou son
  code replié ouvre le **menu de la cellule** : exécuter, copier, couper,
  coller, fusionner, insérer, déplacer et supprimer (les cellules
  sélectionnées quand la cellule en fait partie). Un clic droit dans le
  texte d’une cellule ouvre le menu du texte (couper, copier et coller du
  texte), avec **Scinder la cellule**.
- Une cellule Markdown avec des titres ouvre une **section** : les
  cellules qui la suivent jusqu’au prochain titre de même niveau ou plus
  haut. La flèche à gauche de son en-tête (celle de l’explorateur), ou
  `Tab` sur la cellule rendue, la replie : ses cellules sont masquées et
  une note dit combien, un clic sur la note la déplie. `Shift+Tab` replie
  toutes les sections, ou les déplie toutes quand elles sont toutes
  repliées. Les sorties d’une cellule de code viennent sous un en-tête
  `Out [n]:` (`n` : l’exécution qui les a produites) ; un clic dessus les
  masque, l’en-tête dit alors combien sont masquées. La flèche au début de
  l’en-tête d’une cellule de code replie son code : seule sa première
  ligne reste, avec le nombre de lignes qui suivent ; un clic dessus (ou
  `Entrée`) le déplie. Les trois sont gardés dans le notebook comme
  JupyterLab les garde : un
  notebook replié ici s’ouvre replié dans JupyterLab. Les cellules
  repliées s’exécutent quand même avec **Tout exécuter** ; `Ctrl+Up` /
  `Ctrl+Down` et `Shift+Enter` les sautent, et aller à une cellule masquée
  (depuis la tagbar, ou une cellule insérée dans une section repliée)
  déplie sa section.
- `Ctrl+K Ctrl+O` (ou le bouton de liste après celui du noyau) affiche la
  **barre de symboles** à côté des cellules : les titres des cellules
  Markdown, imbriqués par niveau. Elle suit la cellule courante ; `Enter`
  ou un clic va à la cellule du titre, `Esc` revient aux cellules, `q` ou
  `Ctrl+K Ctrl+O` la masque. Un nouvel onglet notebook l’affiche quand
  Préférences → Éditeur affiche la barre de symboles des nouveaux onglets.
- La barre ajoute une cellule de code (bouton `<>`) ou Markdown (bouton
  M↓) sous la cellule courante. Son menu **⋯**, au bout à droite, efface
  toutes les sorties (**Effacer les sorties**) et ouvre le fichier en texte
  JSON dans un onglet d’édition (**Éditer en JSON**). Dans un panneau
  étroit, les boutons de gauche sont coupés en premier : le bouton du
  noyau, celui de liste et le menu restent visibles.
- Le notebook s’enregistre tout seul peu après chaque modification, à la
  fermeture de l’onglet et en quittant (`Ctrl+S` enregistre tout de suite ;
  un nouveau notebook fait avec le bouton **+** demande d’abord un nom de
  fichier).
  Il est écrit comme Jupyter l’écrit : une cellule inchangée ne donne aucune
  différence dans git.

Un notebook nbformat 3 ou endommagé s’ouvre en texte.

## Onglets et panneaux

| Touche | Action |
|---|---|
| `Ctrl+S` | Enregistrer (Emacs `C-x C-s`, Vim `:w`) |
| `Ctrl+Shift+S` | Enregistrer sous (Emacs `C-x C-w`, Vim `:saveas`) |
| `Ctrl+W` | Fermer l’onglet (Vim `Ctrl+W c` ; les onglets Emacs et Org-mode gardent `C-w` pour « kill region ») |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Onglet suivant / précédent (Vim `gt` / `gT`, Emacs `C-x <right>` / `C-x <left>`) |
| `Ctrl+R` / `F2` | Renommer le fichier de l’onglet (seulement `F2` dans les onglets Emacs et Org-mode) |
| `Ctrl+Alt+N` | Afficher ou masquer les numéros de ligne |
| Clic du milieu sur le titre | Fermer l’onglet |
| Clic droit sur le titre | Changer le mode, les numéros de ligne, afficher la barre de symboles (code et Markdown), afficher la minicarte (cet onglet seulement), recharger depuis le disque, comparer avec le fichier enregistré / HEAD / un autre fichier, déplacer, diviser ou fermer l’onglet |

### Fichiers modifiés sur le disque

Les onglets ouverts surveillent leur fichier sur le disque selon les
habitudes de leur mode :

- **Notepad** : un tampon sans modification se recharge sur place, en gardant
  le curseur et le défilement. Si vous avez des modifications non enregistrées
  (ou si le fichier a été supprimé), un bandeau en haut de l’onglet propose
  **Comparer** (diff côte à côte avec le disque), **Recharger** et **Garder le
  mien**, et enregistrer (`Ctrl+S`) demande confirmation avant d’écraser les
  changements externes.
- **Vim** : avec `:set autoread` (actif par défaut ; `:set noautoread` le
  désactive), un tampon propre se recharge automatiquement. Sinon Vim prévient
  dans la ligne de commande (`W11` / `W12`) ; `:e!` recharge, `:checktime`
  vérifie le disque, et `:w` refuse d’écraser tant que vous n’utilisez pas
  `:w!`.
- **Emacs** et **Org-mode** : le rechargement automatique est désactivé par
  défaut (`M-x auto-revert-mode` le bascule pour l’onglet). Les changements
  sont signalés dans la zone d’écho ; `M-x revert-buffer` recharge depuis le
  disque, et `C-x C-s` demande `y/n` dans le minibuffer avant d’écraser.

### Le panneau d’édition dédié

Par défaut, les onglets d’édition partagent le panneau d’aperçu. Le bouton
au début de la barre d’onglets (**Séparer l’onglet Aperçu du panneau
principal**, affiché dès qu’un onglet est ouvert) les déplace dans un
panneau à eux, à côté de l’aperçu : vous pouvez ainsi lire un fichier tout
en en éditant un autre. Les onglets canvas, notebook, terminal et vidéo suivent. Le
même bouton (**Fusionner les onglets dans le panneau principal**) les
remet tous en place. Tant que le panneau est affiché, le bouton voisin
(**Échanger les panneaux Aperçu et Édition**) place le panneau d’édition de
l’autre côté de l’aperçu, et inversement ; chaque espace de travail garde
son côté, et les dispositions enregistrées le retiennent.

### Diviser

`Ctrl+Alt+flèches` (ou `Ctrl+Alt+H` / `J` / `K` / `L`) déplace l’onglet
actuel dans un nouveau groupe de ce côté, en divisant le panneau. Depuis le
panneau principal, **droite** ouvre le panneau d’édition dédié ; depuis
celui-ci, **gauche** remet l’onglet en place (l’inverse quand le panneau
d’édition est à gauche de l’aperçu).

Vous pouvez aussi faire glisser un onglet : déposez-le sur une autre barre
d’onglets pour l’y déplacer, ou près du bord d’un éditeur pour diviser ce
côté.

Pour voir deux endroits d’un même fichier à la fois, faites un clic droit
sur le titre de son onglet et choisissez **Diviser à droite** ou **Diviser
en bas** (Emacs `C-x 3` / `C-x 2`, Vim `Ctrl+W v` / `Ctrl+W s`, `:vs` /
`:sp`) : un second onglet montre le même fichier à côté ou en dessous. Les
deux montrent le même texte pendant la frappe et partagent l’historique
d’annulation ; chacun garde son curseur et sa sélection. En fermer un
(Emacs `C-x 0`, Vim `Ctrl+W q` / `:clo`) garde l’autre ouvert, et les
modifications non enregistrées avec ; Emacs `C-x 1`, Vim `Ctrl+W o` /
`:only` ferment les autres vues du fichier. En mode Vim, les vues partagent
un seul Vim : mode, registres et historique d’annulation.

Le menu du clic droit sur le titre d’un onglet copie aussi le nom du
fichier (**Copier le nom**), son chemin depuis la racine de son dépôt git
(**Copier le chemin relatif git**, seulement dans un dépôt) ou son chemin
absolu (**Copier le chemin**).

Enregistrer un fichier dont l’aperçu est rendu depuis son texte (Markdown,
Org, HTML, JSON, le PDF d’un document LaTeX...) met l’aperçu à jour, et
y affiche le fichier même quand l’aperçu montrait un autre fichier ;
sélectionner l’onglet d’un tel fichier, ou y revenir depuis
l’explorateur, l’y affiche aussi (tel
qu’enregistré ; un document LaTeX : son PDF, s’il a été compilé) ;
revenir dans l’explorateur affiche de nouveau sa sélection. Pour
garder l’aperçu tel quel pendant que vous travaillez, décochez **Mettre à
jour l’aperçu** dans le menu contextuel de l’onglet ; le recocher remet
l’aperçu à jour et laisse de nouveau les enregistrements le mettre à jour.

## Choisir le mode d’un onglet

Un nouvel onglet prend le **mode global** affiché dans la barre du haut.
Pour changer le mode d’un seul onglet, faites un clic droit sur son titre
et choisissez **Notepad**, **Emacs** ou **Vim** ; le mode actuel est
marqué. La barre du haut continue d’afficher le mode global.

La section **Éditeur** des Préférences (`Ctrl+,`) règle le mode global
gardé pour les lancements suivants, si les nouveaux onglets affichent les
numéros de ligne et renvoient les longues lignes à la ligne (`-e` sur la
ligne de commande l’emporte pour un lancement), et si les onglets de code
et Markdown affichent la barre de symboles (les onglets ouverts aussi), et
si les onglets d’édition (les onglets ouverts aussi), l’aperçu et l’aide
affichent la minicarte. **Mettre à jour l’aperçu depuis l’éditeur**
décoché fait démarrer chaque onglet, les onglets ouverts aussi, avec
**Mettre à jour l’aperçu** désactivé.

En mode Emacs, `M-x org-mode` active l’édition Org-mode pour n’importe quel
fichier, et `M-x text-mode` la désactive.

La barre en bas d’un onglet renseigne sur son fichier dans le style de son
mode : la branche git, le chemin depuis la racine du dépôt (ou le dossier
courant), une marque en cas de modifications non enregistrées, le langage,
la fin de ligne et l’encodage, la source de la navigation dans le code et,
avec un serveur de langage, le nombre d’erreurs et d’avertissements.

- Notepad : `⎇ main   src/main.c •` à gauche, puis
  `Li 3, Col 7 | 100 % | C | Unix (LF) | UTF-8 | clangd : 1 erreur, 0 avertissement`.
- Emacs : `-U:**-  src/main.c  Top (0%)  L3 C7  Git-main  (C clangd Flymake[1 0])`.
- Vim (style airline) : `NORMAL  ᚠ main  src/main.c [+]` à gauche, puis
  `word  c  utf-8[unix]    42% ☰   42/100 ㏑ :  7` à droite (le mot sous le
  curseur, le type de fichier, l’encodage et le format, le pourcentage,
  ligne/total, colonne) ; le mode et le pourcentage, la ligne et la colonne
  sont dans la couleur du mode.

## Mode Notepad

Les touches d’un éditeur de bureau habituel :

| Action | Touches |
|---|---|
| Couper, copier, coller, tout sélectionner | `Ctrl+X`, `Ctrl+C`, `Ctrl+V`, `Ctrl+A` |
| Annuler, rétablir | `Ctrl+Z`, `Ctrl+Y` ou `Ctrl+Shift+Z` |
| Rechercher, remplacer | `Ctrl+F`, `Ctrl+H` (`F3` / `Shift+F3` : suivant / précédent, `Esc` : fermer) |
| Aller à la ligne | `Ctrl+G` |
| Indenter, désindenter | `Tab`, `Shift+Tab` |
| Aligner à gauche, centrer, à droite, justifier | `Ctrl+L`, `Ctrl+E`, `Ctrl+R`, `Ctrl+J` |
| Commenter ou décommenter les lignes | `Ctrl+/` |
| Monter, descendre les lignes | `Alt+Haut`, `Alt+Bas` |
| Copier les lignes au-dessus, en dessous | `Shift+Alt+Haut`, `Shift+Alt+Bas` |
| Supprimer les lignes | `Ctrl+Shift+K` |
| Formater, actions de code (serveur de langage) | `Shift+Alt+F`, `Ctrl+.` |

Chaque occurrence d’une recherche est surlignée ; la casse est ignorée. Les
touches de lignes prennent les lignes de la sélection (sans la dernière
quand la sélection s’arrête à son début), sinon la ligne du curseur, comme
VS Code. `Ctrl+/` utilise le commentaire du langage du fichier (`//`, `#`,
`--`, `<!-- -->`...) : quand toutes les lignes sont déjà commentées, il les
décommente.

`Ctrl+Shift+P`, de n’importe où, liste les commandes : celles de l’onglet
d’édition (formater, renommer, aller à la définition, déplacer des
lignes...) et de la fenêtre (aller au fichier, rechercher dans les
fichiers, tâches, terminal, préférences), avec leurs touches. Tapez une
partie d’un nom, puis `Entrée` ; les dernières commandes lancées viennent
en premier.

## Mode Emacs

L’allure de GNU Emacs : une ligne de mode et un minibuffer (zone d’écho) en
bas de l’onglet. Ses messages restent en anglais, comme dans Emacs.

| Action | Touches |
|---|---|
| Se déplacer | `C-f` `C-b` `C-n` `C-p`, `M-f` `M-b`, `C-a` `C-e`, `M-<` `M->`, `C-v` `M-v` ; `M-a` `M-e` phrase, `M-{` `M-}` paragraphe, `C-M-f` `C-M-b` expression |
| Plusieurs fois | `C-u 5` avant une commande (`C-u - 5` en arrière) |
| Marquer, couper, copier, coller | `C-SPC`, `C-w`, `M-w`, `C-y` ; `C-k` coupe la ligne, `M-d` / `M-DEL` coupent le mot ; les coupes à la suite forment un seul texte |
| Coupes plus anciennes | `M-y` juste après `C-y` (les mêmes coupes pour tous les onglets) |
| Revenir à la marque | `C-x C-x` l’échange avec le point, `C-u C-SPC` y va, puis aux plus anciennes |
| Recherche incrémentale | `C-s` / `C-r` (`RET` arrête, `C-g` revient en arrière) |
| Remplacement interactif | `M-%`, depuis le point ou dans la région : `y` / `n` à chaque occurrence, `!` toutes les suivantes, `^` revenir, `q` arrêter |
| Annuler, rétablir | `C-/` ou `C-_`, `M-_` |
| Échanger caractères, mots, lignes | `C-t`, `M-t`, `C-x C-t` |
| Joindre les lignes, blancs | `M-^`, `M-SPC` un seul blanc, `C-x C-o` lignes vides |
| Commenter les lignes | `M-;` |
| Remplir le paragraphe, casse | `M-q` (`C-u 80 C-x f` règle la largeur), `M-u` / `M-l` / `M-c` |
| Aller à la ligne | `M-g g` |
| Macro clavier | `F3` enregistre, `F4` termine puis rejoue (`C-u 0 F4` : jusqu’à la fin du texte) |
| Rectangle, registre | sélectionner `C-x SPC` (puis `C-w`, `M-w`, `C-t`), `C-x r k`, `C-x r y`, `C-x r t` ; `C-x r s x`, `C-x r i x`, `C-x r SPC x`, `C-x r j x` |
| Expression régulière | rechercher `C-M-s` / `C-M-r`, remplacer `C-M-%` (`\(...\)` un groupe, `\1` dans le remplacement) |
| Commande shell | `M-!`, avec la région `M-\|` (`C-u` avant : la sortie va dans le texte) |
| Commandes par leur nom | `M-x` (`Tab` complète, `M-p` les précédentes) |

`C-g` ou `Esc` annule une commande dans le minibuffer.

## Documents LaTeX

`F7` dans un fichier `.tex` compile son document (une tâche de
compilation, voir [Tâches de compilation et de
test](code-navigation.md#tâches-de-compilation-et-de-test)) et affiche le PDF
dans l’aperçu ; l’enregistrer (`Ctrl+S`, `:w`, `C-x C-s`) fait de même en
arrière-plan, comme Overleaf, sauf si **Préférences → Éditeur → Compiler
les documents LaTeX à l’enregistrement** est décoché. Le PDF suit ensuite le curseur : se déplacer dans le fichier `.tex` fait
défiler l’aperçu jusqu’à l’endroit de la ligne (SyncTeX, par la commande
`synctex` de TeX Live), à la hauteur du curseur dans l’éditeur. Après une
compilation, l’endroit reste où il était dans l’aperçu. Et dans l’autre
sens : `Ctrl+clic` sur une page du PDF ouvre la source à la ligne de cet
endroit (`synctex edit`), y compris dans un fichier de chapitre.

- La commande est `latexmk` s’il est installé, sinon Tectonic, sinon
  `pdflatex`, `xelatex` ou `lualatex` lancé une fois. Le moteur vient d’une
  ligne `% !TEX program = xelatex`, sinon des paquets (`fontspec`,
  `unicode-math` et `polyglossia` demandent XeLaTeX ; `luacode` LuaLaTeX).
  Un `latexmkrc` dans le dossier du document le choisit à la place : comme
  il peut lancer n’importe quel programme, la question est posée une fois par
  dossier.
  L’[onglet Diagnostics](lookinfiles:diagnostics#latex) indique lequel est
  trouvé.
- Un chapitre est compilé par son document principal : le fichier nommé par
  une ligne `% !TEX root = ../main.tex`, sinon le document de son dossier
  (ou du dossier au-dessus) qui l’inclut avec `\input` ou `\include`,
  sinon `main.tex`.
- Les erreurs, avertissements et boîtes mal remplies vont dans l’onglet
  **Build**, lus dans le `.log` du document, avec la ligne source de chaque
  erreur. `Enter` ou un double-clic ouvre l’endroit dans un onglet
  d’édition, `F8` / `Shift+F8` passent de l’un à l’autre, et ils sont
  soulignés dans l’éditeur et listés dans Problèmes. Quand il n’y a pas de
  PDF, l’onglet Build passe devant pour dire pourquoi.
- `Shift+F7` propose aussi `latexmk -C` (supprimer les fichiers de la
  compilation), les autres tâches du projet (un `Makefile` au-dessus…), et
  fait de l’une d’elles celle que `F7` lance là ; un enregistrement compile
  toujours le document. `Ctrl+F7` arrête une compilation.
- Les fichiers de la compilation (`.aux`, `.log`, `.synctex.gz`...) sont
  écrits à côté du document. Un enregistrement pendant une compilation la
  relance ; il n’arrête jamais une autre tâche (un `make test` en cours).
- Sur une machine distante, le document est compilé là-bas (`latexmk` doit
  y être installé).
- Avec [texlab](https://github.com/latex-lsp/texlab) installé (le serveur
  de langage de LaTeX, voir l’[onglet
  Diagnostics](lookinfiles:diagnostics#lsp-latex)), les fonctions pour le
  code marchent dans les fichiers `.tex` et `.bib` : complétion des
  commandes, des environnements, des clés de `\ref` et de `\cite` (lues
  dans les fichiers `.bib`), aller au `\label` ou à l’entrée de la
  bibliographie (`F12`), les références d’un label (`Shift+F12`), renommer
  un label dans tous les fichiers (`Shift+F2`).
- Pour écrire, dans tous les modes : `Enter` après `\begin{itemize}` ajoute
  la ligne intérieure et `\end{itemize}` ; taper dans le nom d’un `\begin`
  renomme aussi son `\end` (et inversement) ; `Ctrl+Shift+\` (Emacs
  `C-M-a` / `C-M-e`, Vim `%`) va au `\begin` / `\end` correspondant.
  `Ctrl+B` / `Ctrl+I` mettent `\textbf{}` / `\textit{}` autour de la
  sélection, `Ctrl+K Ctrl+E` un environnement autour des lignes
  sélectionnées (ou un nouveau) et `Ctrl+K Ctrl+W` n’importe quelle
  commande ; Emacs a les touches d’AUCTeX (`C-c C-e`, `C-c C-f C-b`,
  `C-c ]`…), Vim `:Env {nom}`. Voir [les touches](../keyboard.md#latex-editing)
  (en anglais).

## Fonctions pour le code

Dans les fichiers source, chaque mode peut aller à une définition, lister
les références et afficher des fiches d’aide. Voir
[la navigation dans le code](code-navigation.md).

Les lignes modifiées depuis le dernier commit ont une barre colorée dans la
marge (vert : ajoutée, bleu : modifiée, rouge : supprimée), mise à jour
pendant la frappe. Voir [Git](git.md).

Les listes complètes des touches de chaque mode sont dans la
[référence du clavier](../keyboard.md#editor-tabs) (en anglais).
