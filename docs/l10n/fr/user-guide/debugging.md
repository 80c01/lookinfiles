# Débogage

LookinFiles débogue les programmes avec les débogueurs de VS Code, par le
Debug Adapter Protocol : **lldb-dap** (ou GDB 14 et plus, `gdb -i dap`)
pour les langages compilés (C, C++, Rust, Zig, Go...) et **debugpy** pour
Python. Ce sont des programmes à part : installez-en un, LookinFiles le
lance quand il le faut (l’onglet [Diagnostics](diagnostics.md) ne les
vérifie pas encore).

## Les touches

Les mêmes dans les trois modes d’édition, et dans les onglets **Debug** et
**Build** :

| Action | Touches |
|---|---|
| Lancer le débogage (après compilation), continuer | `F5` |
| Choisir de nouveau le programme et lancer | `Ctrl+F5` |
| Arrêter | `Shift+F5` |
| Relancer | `Ctrl+Shift+F5` |
| Mettre en pause | `F6` |
| Point d’arrêt sur la ligne du curseur (poser ou retirer) | `F9`, ou un clic à gauche des numéros de ligne |
| Pas à pas principal, détaillé, sortant | `F10`, `F11`, `Shift+F11` |

La palette de commandes (`Ctrl+Shift+P`) les propose aussi.

## Lancer

`F5` dans un onglet d’édition lance le programme de son fichier :

- un fichier **Python** est lancé lui-même (enregistré d’abord s’il a
  changé), par le Python de son projet : celui choisi pour son dossier
  (comme pour les notebooks), sinon celui de son environnement virtuel
  (`.venv`, `venv` ou `env`, jusqu’en haut du dépôt), sinon `python3`.
  debugpy doit être installé dans ce Python, ou pour `python3` : `python3`
  fait alors tourner le débogueur et le Python de l’environnement virtuel
  lance le programme ;
- pour un langage **compilé**, le projet est d’abord compilé par sa tâche,
  comme avec `F7` (`make`, `cargo build`... : voir l’onglet Build) ; une
  compilation qui échoue arrête là, un projet sans fichier de build est
  débogué tel quel. La première fois, un dialogue demande ensuite le
  programme, compilé avec les informations de débogage (`-g`), et ses
  arguments : il propose le programme le plus récent du projet (dans son
  dossier, `build/`, `target/debug/`, `bin/`...). Le choix est gardé pour le
  projet, même après un redémarrage : le `F5` suivant le compile et le
  débogue aussitôt. `Ctrl+F5` le redemande.

Le programme tourne dans le dossier de son projet. Sa sortie, et ce que dit
le débogueur, vont dans la console de l’onglet **Debug**.

## Configuration

Dépliez **Configuration** en haut de l’onglet **Debug** pour voir et changer
la façon dont le projet du fichier courant est débogué. Un changement est
gardé pour le projet aussitôt ; le `F5` suivant l’utilise.

| Champ | Quoi | Vide |
|---|---|---|
| **Programme** / **Script** | le programme à déboguer, relatif au dossier du projet ou absolu ; pour Python, un autre script que le fichier de l’onglet (`main.py`) | demandé au premier `F5` ; Python : le fichier de l’onglet |
| **Module** (Python) | lancer `python -m module` à la place du script | le script |
| **Arguments** | découpés comme le ferait un shell : `-v "a b"` | aucun |
| **Dossier** | le dossier dans lequel le programme tourne | le dossier du projet |
| **Environnement** | des variables pour le programme : `LOG=debug PORT=8080` | aucune |
| **Python** (Python) | le Python qui le lance : un chemin, le dossier d’un environnement virtuel (`.venv`) ou un nom (`python3.12`) ; les champs proposent ceux trouvés | celui trouvé automatiquement, affiché dans le champ |

**Arrêt au début** met en pause au début du programme, **Compiler
d’abord** (compilé) lance la tâche du projet avant de déboguer, **Mon code
seulement** (Python) n’entre pas dans les bibliothèques.

## Points d’arrêt

Un point d’arrêt est un point rouge à gauche des numéros de ligne ; il reste
sur sa ligne quand vous modifiez le fichier au-dessus. Il est creux tant que
le débogueur ne l’a pas encore pris (GDB les prend une fois le code du
programme chargé), ou quand aucun code n’est sur cette ligne.

## Quand le programme s’arrête

Sur un point d’arrêt, après un pas, ou sur `F6`, l’éditeur montre la ligne
où en est le programme (surlignée, une flèche à côté), et l’onglet
**Debug** :

- la **pile d’appels** (Call Stack) : un clic sur une fonction montre où
  elle a appelé la suivante, et ses variables ;
- les **variables** (Variables) de cette fonction, par groupes (arguments,
  variables locales ; les registres restent repliés) : dépliez une
  structure, un tableau ou un objet pour voir ce qu’il contient ;
- la **console** (Console) : tapez une expression puis `Entrée` pour voir sa
  valeur dans la fonction choisie (`x + 1`, `p->next`, `len(items)`).

Les boutons en haut de l’onglet font ce que font les touches. Fermer
l’onglet (sa croix, `Ctrl+W` ou un clic du milieu sur son titre) garde la
session.

Pas encore : le débogage sur une machine distante, les points d’arrêt
conditionnels, plusieurs configurations par projet, s’attacher à un
processus en cours.
