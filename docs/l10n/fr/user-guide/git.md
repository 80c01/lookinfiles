# Git

Quand le dossier courant est dans un dépôt git, LookinFiles montre ce qui a
changé, sans que vous lanciez quoi que ce soit. Le programme `git` n’est
pas nécessaire : LookinFiles lit le dépôt avec libgit2.

LookinFiles montre l’état du dépôt ; pour indexer, commiter, pousser ou
changer de branche, utilisez git dans le [terminal](terminal.md).
L’affichage se met à jour tout seul après ces commandes.

## Dans l’explorateur

Les fichiers affichent une lettre colorée après leur nom :

| Badge | Signification |
|---|---|
| **M** | Modifié |
| **A** | Ajouté à l’index |
| **D** | Supprimé |
| **R** | Renommé |
| **U** | Non suivi (nouveau fichier pas encore ajouté) |
| **!** | Conflit de fusion |

Un dossier affiche **M** quand il contient des fichiers modifiés, **U**
quand il ne contient que des nouveaux.

La barre en bas de l’explorateur affiche la branche (⎇ `main`), avec `*`
quand le dépôt a des modifications non commitées, et `↑` / `↓` avec le
nombre de commits quand il est en avance ou en retard sur sa branche amont
(par exemple `⎇ main * ↑1 ↓2`). L’aperçu d’un dossier indique la branche et
les fichiers modifiés.

## Barres de modification

Dans l’aperçu d’un fichier texte et dans les onglets d’édition, une barre
dans la marge signale les lignes modifiées depuis le dernier commit, comme
dans VS Code :

- vert : lignes ajoutées ;
- bleu : lignes modifiées ;
- marque rouge : lignes supprimées.

Les onglets d’édition mettent les barres à jour pendant la frappe. La
minicarte les montre le long de son bord gauche.

## L’onglet Git

L’onglet **Git**, à côté de l’onglet **Aperçu**, apparaît quand le dossier
courant est dans un dépôt. Les boutons en haut (ou `v`) passent d’une de ses
cinq vues à l’autre : **Modifications**, **Historique**, **Statistiques**,
**Dépôt** et **Stashes et tags**. Il s’ouvre sur **Historique**.

### Modifications

Ce qui n’est pas encore commité, en trois groupes :

- **Indexé** : ce que contiendra le prochain commit (`git add`) ;
- **Modifications** : ce qui a changé dans les fichiers depuis, non indexé ;
- **Non suivi** : les nouveaux fichiers que git ne suit pas encore.

Chaque groupe est une ligne avec une flèche : un clic dessus, `Entrée` ou
`Gauche` / `Droite` le replient et le déplient (`Gauche` sur un fichier
mène à son groupe) ; chaque groupe reste comme vous l’avez laissé quand la
liste est relue. Un fichier indexé puis modifié de nouveau est dans les
deux premiers groupes. Chaque fichier montre sa lettre d’état (les badges de
l’explorateur), son dossier et les lignes qu’il ajoute et retire
(`+12 −3`). Sélectionnez un fichier pour voir son patch en dessous : ce que
le commit ajoutera pour un fichier indexé, ce qui a changé depuis l’index
pour les autres, le fichier entier pour un fichier non suivi. `Entrée` ou un
double-clic affiche le fichier dans l’aperçu. Le bouton indique combien il
y a de modifications, depuis les autres vues aussi (comptées à partir du
seul statut, aussi vite que `git status`) ; la liste est relue chaque fois
que la vue est affichée et quand le dossier change.

Sous la liste, la zone de commit. Dans la liste, `s` indexe le fichier
sélectionné (un fichier supprimé : sa suppression), ou tous les fichiers du
groupe sélectionné ; `u` le retire de l’index, revenu au dernier commit ;
`d` ou `Suppr` annule ses modifications non indexées, après confirmation (le
fichier revient à ce qui est indexé, sinon commité ; les fichiers non suivis
ne sont pas touchés). `c` mène au message : écrivez-le, puis `Ctrl+Entrée`
(ou **Commiter**) commite ce qui est indexé, avec le nom et l’adresse de
votre configuration git (`user.name`, `user.email`). **Corriger** remplace
plutôt le dernier commit, son message proposé quand la zone est vide.
`Échap` revient à la liste. Le clic droit sur un fichier ou un groupe
propose les mêmes actions. La liste, les badges de l’explorateur et
l’Historique sont relus après chacune ; ce qui a échoué (pas d’identité, un
conflit restant, rien d’indexé) s’affiche sous le message.

### Historique

L’historique, du plus récent au plus ancien, avec le graphe, le commit, le
message (précédé de badges colorés pour `HEAD`, les branches locales et
distantes, et les tags), l’auteur et la date de chaque commit (relative,
complète dans son infobulle). Le graphe dessine chaque commit par un point
sur la ligne de sa branche, chaque commit au-dessus de ses parents, avec une
couleur par ligne : un merge envoie une ligne vers la branche qu’il a
intégrée, et les lignes se rejoignent là où les branches sont parties. Il
est masqué tant qu’un filtre est actif, car les commits écartés couperaient
ses lignes.

La liste montre les commits de la branche courante (`HEAD`). **Toutes les
branches** (ou `a` dans la vue) y ajoute ceux de toutes les branches locales
et distantes et de tous les tags, comme `git log --all` : le graphe montre
alors chaque branche à côté des autres. Sélectionnez-en un pour voir son diff complet en dessous,
sous une ligne donnant son hash, son sujet, son auteur et sa date. Les 100
commits les plus récents sont lus d’abord ; faire défiler jusqu’au bas de la
liste (ou y amener la sélection) lit les 100 suivants.

**Historique Git** dans le menu du clic droit d’un fichier ou d’un dossier
de l’explorateur ne montre que les commits qui l’ont modifié (les
renommages ne sont pas suivis) : son chemin s’affiche à côté du champ de
filtre, et sa croix ramène tous les commits.

Le champ au-dessus de la liste filtre l’historique : seuls restent les
commits dont le message, l’auteur (nom ou e-mail) ou le hash contiennent
chaque mot tapé (sans tenir compte de la casse), cherchés dans tout
l’historique et pas seulement parmi les commits affichés. À côté, le nombre
de commits listés (les suivants qui correspondent sont lus de la même façon).
`Ctrl+F`, `/` en mode Vim ou `C-s` en mode Emacs y mènent depuis la liste ;
`Entrée` ou `Bas` ramènent à la liste, `Échap` le vide.

Un clic droit sur un commit copie son hash, son hash court ou son message
complet. `Ctrl+C` (`y` en mode Vim, `M-w` en mode Emacs) copie le hash du
commit sélectionné.

Les touches de navigation du mode global se déplacent dans la liste
(`j` / `k` en Vim, les flèches dans tous les modes).

### Statistiques

Combien de commits, par combien d’auteurs, du premier mois au dernier,
puis :

- **Les douze derniers mois** : un carré par jour, une colonne par semaine
  (le lundi en haut), plus foncé avec plus de commits ;
- **Par jour de la semaine et par heure** : un cercle par heure de chaque
  jour, plus grand avec plus de commits, à l’heure de chaque auteur (dans
  son propre fuseau horaire) ;
- **Par mois** : une barre par mois depuis le premier commit (par année
  au-delà de six ans) ;
- **Auteurs** : leurs commits, leur part et les mois de leurs premier et
  dernier commits, du plus actif au moins actif (les 20 premiers) ;
- **Langages** : les fichiers du dernier commit (`HEAD`) par langage : une
  barre de la part des lignes de chaque langage, puis pour chacun ses
  fichiers, ses lignes, ses lignes non vides, sa taille et sa part (les 15
  premiers, les autres additionnés). Le langage vient du nom ou de
  l’extension du fichier, ou de la ligne `#!` d’un script. Seuls les
  fichiers suivis par git sont comptés ; les fichiers binaires, ceux de plus
  de 8 Mio, et ceux générés ou tiers (les fichiers de verrouillage comme
  `package-lock.json` ou `Cargo.lock`, les fichiers minifiés `.min.js`, les
  dossiers `node_modules/`, `vendor/`, `third_party/`, `dist/`…, et les
  fichiers marqués `linguist-generated` ou `linguist-vendored` dans
  `.gitattributes`) sont laissés de côté, et le résumé dit combien.

Chaque carré, cercle et barre donne son nombre dans son infobulle. Tout
l’historique est compté quand la vue est affichée, et de nouveau après un
commit ; les fichiers, de nouveau seulement si le commit les a changés.

### Dépôt

La configuration du dépôt :

- **Identité** : le nom et l’e-mail avec lesquels vos commits sont faits,
  et d’où vient chacun (**Système**, **Global** : votre `~/.gitconfig`,
  **Dépôt** : son `.git/config`) ; **Non défini** s’il manque ; si les
  commits sont signés, et avec quelle clé.
- **Remotes** : chaque remote et son URL (l’URL de push aussi quand elle
  diffère).
- **Branches** : chaque branche locale (celle extraite en gras), sa branche
  amont et combien de commits sont à pousser (`↑`) ou à tirer (`↓`), **à
  jour**, **pas d’amont**, ou **amont disparu** quand sa branche distante a
  été supprimée.
- **Configuration** : chaque réglage avec son niveau ; un réglage redéfini
  à un niveau plus proche est barré (il ne s’applique pas). Le champ
  au-dessus filtre les réglages (nom ou valeur).

Les mots de passe et les jetons ne sont jamais affichés : dans les URL
(`https://moi:•••@hôte/...`) et dans les réglages qui en contiennent
(jetons, mots de passe, en-têtes HTTP supplémentaires). La vue ne fait que
montrer la configuration ; **Modifier .git/config** et **Modifier la
config globale** ouvrent ces fichiers dans un onglet d’édition. Elle est
relue chaque fois qu’elle est affichée.

### Stashes et tags

Deux groupes, qui se replient comme ceux de **Modifications** :

- **Stashes** : ce que `git stash` a mis de côté, du plus récent au plus
  ancien : son nom (`stash@{0}`), son message (la branche et le commit sur
  lesquels il a été fait) et son âge ;
- **Tags** : chaque tag, du plus récent au plus ancien : son nom, son
  message (sinon le sujet de son commit), son commit et sa date ; son
  infobulle dit s’il est annoté (`git tag -a`) ou léger.

Sélectionnez un stash pour voir en dessous ce qu’il change par rapport au
commit sur lequel il a été fait (`git stash show --patch`), puis les
fichiers non suivis qu’il contient quand il a été fait avec `git stash -u`.
Sélectionnez un tag pour voir son auteur, sa date et son message quand il
est annoté, puis son commit et le diff de ce commit (`git show`). Un clic
droit copie le nom, le hash ou le message ; `Ctrl+C` (`y` en mode Vim,
`M-w` en mode Emacs) copie le nom. La vue ne fait que les montrer : pour
appliquer, supprimer ou créer un stash ou un tag, utilisez git dans le
terminal. Elle est relue chaque fois qu’elle est affichée.

## Fichiers diff et patch

Un fichier `.diff` ou `.patch` s’affiche avec un résumé des fichiers qu’il
modifie et des lignes colorées ; `m` montre le texte brut.
