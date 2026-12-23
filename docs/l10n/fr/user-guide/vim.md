# Mode Vim

Le mode Vim est un moteur Vim avec la vraie grammaire, pas une poignée de
raccourcis : `["x][nombre]opérateur[nombre]mouvement`, objets texte,
registres, marques, la répétition par le point, macros, bloc visuel et
commandes Ex sur des plages.

Pour l’utiliser partout, démarrez avec `lookinfiles -e vim` ou choisissez
**Vim** dans la barre d’état ; l’explorateur et l’aperçu se déplacent alors
aussi avec `j` / `k`, `gg` / `G`, `/`, `n` / `N`. Pour l’utiliser dans un
seul onglet, faites un clic droit sur le titre de l’onglet et choisissez
**Vim**.

## La ligne d’état

En bas de l’onglet : le badge du mode (NORMAL, INSERT, VISUAL…), les
touches tapées jusque-là, `recording @x` pendant l’enregistrement d’une
macro, et la règle. Les messages restent en anglais, comme dans Vim.
`:`, `/` et `?` ouvrent la ligne de commande, avec :

- l’historique : `Up` / `Down` ;
- la complétion des commandes et des options de `:set` : `Tab` /
  `Shift+Tab` (toutes les correspondances sont listées, comme le wildmenu
  de Vim) ;
- `Ctrl+R x` insère le registre `x`.

## Ce qui marche

| Domaine | Pris en charge |
|---|---|
| Opérateurs | `d` `c` `y` `>` `<` `=` `g~` `gu` `gU` `g?` `gq` `gw` `gc`, doublés pour les lignes (`dd`, `gUU`) |
| Commentaires | `gcc`, `gc` avec un mouvement ou sur une sélection : commente, ou décommente si toutes les lignes le sont |
| Shell | `:%!sort`, `!ip` puis une commande, `!!` pour la ligne : remplace des lignes par la sortie d’une commande ; `:!cmd` la montre. La fenêtre attend la commande, 10 secondes au plus |
| Entourer | `ysiw"` met des guillemets autour d’un mot, `yss)` des parenthèses autour de la ligne, `cs'"` les change, `ds(` les retire, `gS` agit sur une sélection ; `t` est une balise (`ysiwtb` puis `Entrée`) |
| Mouvements | Mots, fins de ligne, `f` `t` `F` `T` `;` `,`, `%`, paragraphes, phrases, `H` `M` `L`, `[[` `]]`… |
| Revenir | `g;` / `g,` aux derniers endroits modifiés, `gf` / `gF` au fichier nommé sous le curseur, `Ctrl+^` au fichier édité avant |
| En mode Insertion | `Ctrl+R =` écrit la valeur d’une expression (`6*7`, `strftime('%F')`), `Ctrl+X Ctrl+O` ouvre la liste de complétion |
| Décalages de recherche | `/motif/e` va au dernier caractère de la correspondance (`d/motif/e` l’efface aussi), `/motif/+1` une ligne plus bas ; `n` garde le décalage |
| Objets texte | `iw` `aw`, `is` `as`, `ip` `ap`, parenthèses et crochets, guillemets, balises (`it` `at`), la correspondance suivante de la recherche (`gn` : `cgn`, puis `.` pour chacune) |
| Registres | `"a`–`"z` (`"A` ajoute), `"0`, `"1`–`"9`, `"-`, `"_`, `"+` / `"*` (presse-papiers du système, aussi celui par défaut) |
| Visuel | `v` `V` `Ctrl+V`, `gv`, `o` ; `I` / `A` / `c` sur chaque ligne d’un bloc |
| Annulation | `u` / `Ctrl+R`, une commande entière par pas |
| Marques et sauts | `m{a-z}`, `m{A-Z}` (entre fichiers), `` `a `` / `'a`, `Ctrl+O` / `Tab`, `:marks`, `:jumps` |
| Macros | `qa` … `q`, `@a`, `@@`, `@:` |
| Recherche | `/` `?` avec les expressions régulières de Vim, incrémentale, toutes les occurrences surlignées avec un compteur `[n/total]` ; `*` `#`, `:noh` |
| Ex | `:s`, `:g` / `:v`, `:d`, `:y`, `:m`, `:t`, `:normal`, `:sort`, `:retab`, `:center`… sur des plages (`%`, `'<,'>`, `/motif/`…) |
| Fichiers et onglets | `:w[!]`, `:wq`, `:x`, `ZZ`, `:q!`, `:e[!]`, `:checktime`, `:saveas`, `gt` / `gT`, `:tabn` / `:tabp` |

`:%s/ancien/nouveau/gc` interroge pour chaque occurrence : `y` la remplace,
`n` la laisse, `a` la remplace ainsi que toutes les suivantes, `l` la remplace
et s’arrête, `q` ou `Esc` arrête. `u` annule ensuite le tout d’un coup.

`:w autre.txt` écrit une copie, l’onglet garde son fichier (`:saveas autre.txt`
en change) ; `:'<,'>w extrait.txt` écrit les lignes sélectionnées. Un fichier
existant n’est écrasé qu’avec `!` (`:w! autre.txt`). `|` sépare les commandes
d’une ligne : `:%s/a/b/ | w`.

`:wa` enregistre tous les fichiers modifiés des onglets d’édition de l’espace
de travail, `:qa` ferme ces onglets (aucun si l’un a des modifications non
enregistrées, `:qa!` les abandonne), `:wqa` fait les deux.

## Options

`:set` connaît `ignorecase`, `smartcase`, `hlsearch`, `incsearch`,
`wrapscan`, `expandtab`, `autoindent`, `autoread`, `shiftwidth`, `tabstop`,
`softtabstop`, `textwidth`, `clipboard`, `scrolloff`, `number`,
`relativenumber` et `wrap`, avec les formes `no` / `inv` / `!` / `?` / `+=`.

`:set textwidth=80` coupe la ligne à un blanc quand la frappe dépasse la
colonne ; dans un fichier source, seuls les commentaires sont coupés (leur
marque est répétée). `gq` met en forme les lignes déjà écrites (à 79 colonnes
quand l’option vaut 0, sa valeur par défaut).

Comme dans Vim, le saut de ligne de fin de fichier n’est pas une ligne vide
de plus, et `~` marque les lignes d’écran sous la dernière ligne.
`fixendofline` (`fixeol`, actif par défaut) ajoute ce saut à l’écriture d’un
fichier qui n’en avait pas ; `:set nofixeol` laisse le fichier sans.

`:set` dans un onglet vaut aussi pour les fichiers ouverts ensuite ; les
options de recherche, `clipboard` et `timeoutlen` changent dans tous les
fichiers ouverts. `:setlocal` ne vaut que pour ce fichier.

## Votre vimrc

Le premier onglet Vim lit `~/.config/lookinfiles/vimrc` (votre `~/.vimrc`
n’est pas lu). Il accepte les options, les raccourcis et la touche `<leader>` :

```vim
" un commentaire
set shiftwidth=2 number textwidth=80
let mapleader = " "
nnoremap <leader>w :w<CR>
nnoremap <leader>s :%s//g<Left><Left>
inoremap jk <Esc>
```

| Commande | Raccourcis valables |
|---|---|
| `:map` / `:noremap` | en mode Normal, en mode Visuel et après un opérateur |
| `:nmap` / `:nnoremap` | en mode Normal |
| `:vmap` / `:vnoremap` (`x`...) | en mode Visuel |
| `:omap` / `:onoremap` | après un opérateur |
| `:imap` / `:inoremap` | en mode Insertion |
| `:unmap`, `:nunmap`..., `:mapclear`, `:nmapclear`... | supprimés |

Avec `nore`, les touches obtenues ne sont pas remplacées à leur tour. `:nmap`
seul liste les raccourcis. Une touche qui peut commencer un raccourci attend
la suivante pendant `timeoutlen` millisecondes (1000). Les touches `<Alt>` et
de fonction, `<expr>`, `:cmap` et les scripts Vim ne sont pas pris en charge ;
la première ligne non comprise est affichée à l’ouverture de l’onglet, les
autres sont lues quand même. `:source` relit le fichier.

## Navigation dans le code

`gd` ou `Ctrl+]` va à la définition, `gD` à la déclaration, `K` affiche une
fiche d’aide, `gr` liste les références, `:Symbols` les symboles du
fichier, `:TagbarToggle` (ou `:Tagbar`) les affiche à côté du texte,
`:tag nom` trouve un nom. `Ctrl+O` / `Tab` reviennent en arrière, d’abord
dans le fichier puis d’un fichier à l’autre. Dans les fichiers qui ne sont
pas du code, `gd` garde son sens Vim (première occurrence). Voir
[la navigation dans le code](code-navigation.md).

## Touches de fenêtre

`Ctrl+W w` / `Ctrl+W W` déplacent le focus vers le panneau suivant /
précédent, et `Ctrl+W c` ferme l’onglet. Les onglets Vim gardent `Ctrl+P`
pour Vim : la recherche de fichiers n’est donc pas accessible depuis eux
avec cette touche ; utilisez-la depuis l’explorateur ou l’aperçu.

Chaque touche est listée dans la
[référence du clavier](../keyboard.md#editor-tabs) (section du mode Vim, en
anglais).
