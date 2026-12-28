# Options, syntaxe et sorties

Une option change le comportement d’une commande. Aède distingue options réellement partagées, familles réutilisées à portée limitée et réglages spécialisés. Ne pas supposer qu’une option connue fonctionne partout : le tableau de chaque commande fait référence.

## Présentation et données partagées

| Option | Sens |
| --- | --- |
| `--data DOSSIER` | Dossier de données Aède, pas dossier musical à scanner. Concerne les opérations utilisant les données mémorisées. |
| `--no-color` | Désactiver les couleurs ANSI du terminal. |
| `--help`, `-h` | Montrer index ou aide de commande et s’arrêter. |
| `--version`, `-v`, `-V` | Afficher la version et s’arrêter. |

Ordre des données : `--data`, `AEDE_HOME`, `$XDG_DATA_HOME/aede`, `~/.local/share/aede`, puis `.aede` du dossier courant si HOME est absent. L’inspection directe n’exige pas de catalogue ; la lecture utilise encore les données pour sélections/historique. Garder le même emplacement avec le serveur.

## Saisir les valeurs

```sh
aede albums --limit 10
aede albums --limit=10
aede track "So What" --artist "Miles Davis"
aede play "/path/to/audio.flac" --bass -2
aede note album "Kind of Blue" --file -
aede file -- ./-track.flac
```

`--option valeur` et `--option=valeur` fonctionnent. Chemins/nombres/mots-clés prennent un élément. Les options de noms (`--artist`, `--album`, `--with`, `--genre`, `--label`, `--comment`, `--role`, `--country`, `--text`, `--from`, `--tag`, `--query`, `--collection`, `--instrument`) absorbent les mots jusqu’à la prochaine option : placer le nom positionnel d’abord. Citer chemins et noms composés. `--` arrête la lecture d’options pour un chemin commençant par tiret. `-` seul lit l’entrée standard des notes. Graves/aigus acceptent spécialement les nombres négatifs (`--bass -2` ou `--bass=-2`).

Raccourcis séparés : `-j` signifie `--json` de portée limitée ; `-o FICHIER` signifie `--output`. `-o=FICHIER` fonctionne. Ne pas combiner les lettres (`-jo` n’est pas déclaré). Options inconnues/valeurs manquantes sont vérifiées avant aide/version. Répéter une option garde actuellement sa dernière valeur ; l’écrire une fois évite un remplacement involontaire.

Les indicateurs sans valeur comme `--yes`, `--json` et `--help` refusent une valeur accolée, y compris `=false`, `=true` et un `=` vide. Ils agissent par leur présence et ne prennent pas une valeur booléenne. Ce contrôle précède aide/version, confirmation et toute modification ; omettre `--yes` pour conserver la demande de confirmation.

`--source` exige un nom de fournisseur ou d’outil qui ne soit pas vide ou composé uniquement d’espaces, y compris pour filtrer les propositions ou relations. Pour les opérations de filtrage, omettre cette option pour inclure toutes les sources. Les noms non vides gardent leur écriture littérale ; citer un nom contenant des espaces. Les valeurs vides destinées à effacer un champ de texte restent utilisables.

## Familles réutilisées

Pagination : `--limit N`, `--offset N`, `--all` seulement sur les commandes listées ci-dessous. N entier ; limite positive, décalage depuis zéro ; all et limit incompatibles. Une liste paginée demande généralement 50 lignes, certains rapports moins pour leurs listes secondaires. L’export garde les lignes filtrées/paginées ; demander tout volontairement.

Sortie : choisir CSV, JSON ou M3U si proposé. `--output`/`-o` écrit un véritable export, pas toute page humaine. `--separator` exige CSV ; `export --tracks` exige CSV. CSV cite les titres contenant des virgules : un outil qui coupe aveuglément à chaque virgule casse ces colonnes. `--separator tab` convient aux traitements simples à tabulations. M3U garde des chemins, sans copier l’audio.

Le séparateur CSV est un caractère, ou `tab`. Le guillemet double, le retour chariot et le saut de ligne sont refusés avant publication car ils servent à citer les cellules ou à séparer les enregistrements. Les valeurs des cellules citées conservent ces caractères.

La destination d’export est contrôlée avant toute modification des données personnelles. Aède refuse ses stores actifs, ses verrous, les fichiers de journal et de mémoire partagée de SQLite, le dossier des photos de la collection physique, les fichiers audio existants, les liens symboliques et les cibles non ordinaires. Un rapport ordinaire est remplacé atomiquement après écriture complète. Les dossiers de destination manquants peuvent être créés. Sous Unix, un nouveau fichier d’export est réservé à son propriétaire et un remplacement conserve les permissions existantes. L’affichage humain échappe les instructions de contrôle des notes, chemins et métadonnées. Les exports JSON/CSV gardent les valeurs originales. Traitez le texte CSV comme une donnée non fiable à l’ouverture dans un tableur.

Les noms d’état réservés comme `USER.JSON` sont protégés même avant la création de `user.json`. La garde réserve aussi les variantes de casse ASCII ambiguës dans les dossiers d’état pas encore créés, sans créer de parents ni de fichiers de test. Les chemins existants gardent leur comparaison canonique propre à la plateforme. Les destinations positionnelles de sauvegarde ont la même protection.

La destination d’un export ou d’une sauvegarde doit inclure un nom de fichier. Un chemin terminé par un séparateur de dossier de la plateforme est refusé avant toute création de dossier.

Le contrôle porte aussi sur les dossiers parents. Un rapport ne peut donc pas créer un dossier à la place d’un futur fichier de données. Les copies numérotées de migration SQLite sont réservées dans le dossier de données. La commande de copie applique les mêmes protections aux fichiers de données, aux verrous, aux copies de migration et aux photos gérées avant d’écrire les fichiers de destination, y compris avec `--replace`.

Les séquences de contrôle des textes sources restent littérales même si elles ressemblent aux codes de couleur ANSI d’Aède. Désactiver les couleurs retire les styles de l’application, sans supprimer des caractères du nom d’un fichier ou d’un tag. Les marqueurs d’Aède gardent leurs couleurs lorsqu’elles sont activées ; les exports machine conservent les valeurs sources originales.

Cela concerne aussi les tableaux de changements et de chemins illisibles du scan, les aperçus de playlists et les renommages de copie. L’échappement d’affichage précède le raccourcissement des chemins et ne change jamais ceux utilisés pour scanner, créer les playlists ou copier. Les rapports structurés du scan conservent les chemins et motifs d’erreur d’origine.

Confirmation : `--yes` existe pour reset, history, fetch, backup, restore, le remplacement/la suppression protégés de préréglages et les modes `--forget` d’import/sources. Il accepte leur confirmation réelle, sans ignorer les erreurs. Sans terminal, une confirmation nécessaire refuse sauf acceptation volontaire.

Réutilisation : `--full` concerne scan/check/spectrum/fetch/fingerprint avec des effets différents ; analyze utilise `--force`. Ne pas déduire l’effet du nom seul.

<div id="forgetting-data-and-migrating-scripts" data-legacy-anchor></div>

## Suppressions et migration des scripts

`import --forget` et `sources --forget` présentent le répertoire de données, les filtres et les nombres à retirer avant de demander `yes`. La sélection et la publication partagent le verrou d’écriture, y compris en délégation. Une réponse négative/vide ou EOF annule avec le code 0 sans modifier les données. Sans terminal, un retrait non vide refuse avec le code 1 et un diagnostic sur stderr, sauf présence de `--yes`. Envoyer `yes` par un pipe ne constitue pas ce consentement. La déconnexion d’un client délégué ne confirme rien. Une sélection vide réussit sans question ni réécriture.

Sur ces deux commandes, `--yes` exige `--forget`. Il conserve les filtres source/dossier/attente et les validations d’entrée, de permissions et de stockage. `sources` peut retirer des revues et exclusions de crédits même sans preuve en cache ; des mesures importées peuvent ne plus avoir de rapport d’origine. Conserver une sauvegarde complète si une récupération est nécessaire. Aucun de ces modes ne supprime musique, tags ou rapports d’origine.

Ce changement modifie le contrat des scripts. Les anciennes versions supprimaient les données sélectionnées sans confirmation supplémentaire et refusaient `--yes` sur import/sources. Déployer ensemble le binaire compatible et les scripts adaptés, ou fixer explicitement le binaire attendu par chaque script. Ne jamais réessayer automatiquement sans `--yes` après un échec : une erreur quelconque n’indique pas la compatibilité d’une version.

```sh
# Retrait automatisé avec cette politique de consentement :
aede import --forget --pending --data /srv/aede/data --yes
aede sources --forget --source musicbrainz --data /srv/aede/data --yes
```

Vérifier le code de sortie dans les scripts. Une opération sans effet peut légitimement sortir à 0 ; examiner les nombres si un retrait devait avoir lieu. Une annulation interactive retourne aussi 0, comme reset. Cette politique concerne les suppressions import/sources ; les autres usages comme `missing --forget` gardent leur comportement documenté.

## Matrice complète des options reconnues

Cette liste suit répartition et traitements actuels. Elle décrit la portée acceptée, pas toutes les combinaisons valides. Contraintes sur chaque page. `missing` et `merge` refusent `--source` ; `sources --source` exige `--list`, `--forget` ou `--template`. `--compress` et `--quality` sont refusés hors de `copy`.


| Option | Commandes / portée |
| --- | --- |
| `--data` | Partagée (voir ci-dessus) |
| `--dsd-pcm-rate HZ` | [play](play.md), [copy](copy.md) |
| `--ramp-ms N` | [play](play.md) |
| `--assume-alac-layout` | [play](play.md) |
| `--port N` | [serve](serve.md), [cast](cast.md) |
| `--replace` | [scan](scan.md), [copy](copy.md), [cast](cast.md) |
| `--remove` | [roots](roots.md), [relation](relation.md), [missing](missing.md), [collection](collection.md), [love](love.md), [rate](rate.md), [note](note.md), [tag](tag.md), [played](played.md), [history](history.md) |
| `--limit N` | [stats](stats.md), [doctor](doctor.md), [credits](credits.md), [import](import.md), [review](review.md), [relations](relations.md), [missing](missing.md), [query](query.md), [collection](collection.md), [favourites](favourites.md), [notes](notes.md), [history](history.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [genre](genre.md), [labels](labels.md), [label](label.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md) |
| `--sort ORDER` | [query](query.md), [collection](collection.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [labels](labels.md), [years](years.md) |
| `--severity error\|warning\|info` | [doctor](doctor.md) |
| `--artist NAME` | [credit](credit.md), [albums](albums.md), [track](track.md) |
| `--album TITLE` | [track](track.md) |
| `--with NAME` | [artist](artist.md) |
| `--separator ";" / --separator tab` | [query](query.md), [collection](collection.md), [favourites](favourites.md), [notes](notes.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [genre](genre.md), [labels](labels.md), [label](label.md), [years](years.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md), [export](export.md) |
| `--csv` | [query](query.md), [collection](collection.md), [favourites](favourites.md), [notes](notes.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [genre](genre.md), [labels](labels.md), [label](label.md), [years](years.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md), [export](export.md) |
| `--tracks` | [export](export.md) |
| `--m3u` | [query](query.md), [collection](collection.md), [genre](genre.md), [label](label.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md) |
| `--year YYYY` | [albums](albums.md) |
| `--output FILE / -o FILE` | [sources](sources.md), [rules](rules.md), [relations](relations.md), [query](query.md), [collection](collection.md), [favourites](favourites.md), [notes](notes.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [genre](genre.md), [labels](labels.md), [label](label.md), [years](years.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md), [export](export.md) |
| `--threads N` | [scan](scan.md), [analyze](analyze.md), [check](check.md), [copy](copy.md), [spectrum](spectrum.md) |
| `--force` | [analyze](analyze.md) |
| `--show-results` | [analyze](analyze.md) |
| `--json-layout album\|artist` | [analyze](analyze.md) |
| `--genre NAME` | [albums](albums.md) |
| `--label NAME` | [albums](albums.md) |
| `--json / -j` | [integrity](integrity.md), [presets](presets.md), [check](check.md), [accounts](accounts.md), [scan](scan.md), [analyze](analyze.md), [export](export.md), [album](album.md), [artist](artist.md), [track](track.md), [genre](genre.md), [label](label.md), [search](search.md), [albums](albums.md), [artists](artists.md), [genres](genres.md), [labels](labels.md), [countries](countries.md), [years](years.md), [stats](stats.md), [doctor](doctor.md), [credits](credits.md), [favourites](favourites.md), [notes](notes.md), [query](query.md), [collection](collection.md), [relations](relations.md) |
| `--no-color` | Partagée (voir ci-dessus) |
| `--yes` | [reset](reset.md), [history](history.md), [fetch](fetch.md), [backup](backup.md), [restore](restore.md), [import](import.md), [sources](sources.md), [presets](presets.md) ; import/sources exigent `--forget` |
| `--forget` | [import](import.md), [sources](sources.md), [missing](missing.md), [merge](merge.md) |
| `--pending` | [import](import.md) |
| `--list` | [import](import.md), [sources](sources.md), [missing](missing.md), [merge](merge.md), [fingerprint](fingerprint.md) |
| `--discover` | [artist](artist.md) |
| `--members` | [artist](artist.md) |
| `--no-scan` | [roots](roots.md) |
| `--lyrics` | [fetch](fetch.md), [track](track.md), [search](search.md), [play](play.md) |
| `--simple` | [playlist](playlist.md) |
| `--playlist-scope album\|artist\|both` | [playlist](playlist.md) |
| `--artists` | [playlist](playlist.md) |
| `--extras none\|cover\|images\|all` | [copy](copy.md) |
| `--dry-run` | [copy](copy.md), [spectrum](spectrum.md), [playlist](playlist.md), [fetch](fetch.md), [extract](extract.md), [fingerprint](fingerprint.md), [scan](scan.md), [notes](notes.md) |
| `--verify-existing` | [copy](copy.md) |
| `--playlists` | [copy](copy.md) |
| `--waiting` | [notes](notes.md) |
| `--relink REFERENCE` | [notes](notes.md) |
| `--to REFERENCE` | [notes](notes.md) |
| `--undo-relink ID` | [notes](notes.md) |
| `--relinks` | [notes](notes.md) |
| `--verify` | [copy](copy.md) |
| `--safe-names` | [copy](copy.md) |
| `--raw-names` | [copy](copy.md) |
| `--collection NAME` | [copy](copy.md) |
| `--compress FORMAT` | [copy](copy.md) |
| `--quality SETTING` | [copy](copy.md) |
| `--source NAME` | [import](import.md), [sources](sources.md), [review](review.md), [relations](relations.md) |
| `--compilations` | [albums](albums.md) |
| `--no-compilations` | [albums](albums.md) |
| `--role ROLE` | [credit](credit.md), [artists](artists.md), [artist](artist.md) |
| `--comment TEXT` | [albums](albums.md), [track](track.md) |
| `--comments` | [search](search.md) |
| `--notes` | [search](search.md) |
| `--offset N` | [stats](stats.md), [doctor](doctor.md), [credits](credits.md), [import](import.md), [review](review.md), [relations](relations.md), [missing](missing.md), [query](query.md), [collection](collection.md), [favourites](favourites.md), [notes](notes.md), [history](history.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [genre](genre.md), [labels](labels.md), [label](label.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md) |
| `--all` | [stats](stats.md), [doctor](doctor.md), [credits](credits.md), [import](import.md), [review](review.md), [relations](relations.md), [missing](missing.md), [query](query.md), [collection](collection.md), [favourites](favourites.md), [notes](notes.md), [history](history.md), [artists](artists.md), [countries](countries.md), [albums](albums.md), [genres](genres.md), [genre](genre.md), [labels](labels.md), [label](label.md), [artist](artist.md), [album](album.md), [track](track.md), [search](search.md) |
| `--help` | Partagée (voir ci-dessus) |
| `--version` | Partagée (voir ci-dessus) |
| `--full` | [scan](scan.md), [check](check.md), [spectrum](spectrum.md), [fetch](fetch.md), [fingerprint](fingerprint.md) |
| `--follow-symlinks` | [scan](scan.md) |
| `--include-hidden` | [scan](scan.md) |
| `--exclude FOLDER_OR_ID` | [roots](roots.md), [credit](credit.md) |
| `--stars N` | [rate](rate.md) |
| `--text TEXT` | [relation](relation.md), [note](note.md) |
| `--from KIND:NAME` | [note](note.md) |
| `--tag LABEL[,LABEL]` | [relations](relations.md), [relation](relation.md), [notes](notes.md) |
| `--file FILE_OR_-` | [note](note.md) |
| `--append` | [note](note.md) |
| `--query EXPRESSION` | [copy](copy.md), [collection](collection.md), [artists](artists.md), [albums](albums.md) |
| `--export` | [sources](sources.md), [rules](rules.md), [notes](notes.md) |
| `--import FILE` | [sources](sources.md), [rules](rules.md), [notes](notes.md) |
| `--template` | [sources](sources.md) |
| `--artist-ref REF` | [fetch](fetch.md) |
| `--summaries` | [fetch](fetch.md) |
| `--discography` | [fetch](fetch.md) |
| `--covers` | [fetch](fetch.md) |
| `--size VALUE` | [spectrum](spectrum.md), [fetch](fetch.md) |
| `--images` | [fetch](fetch.md), [extract](extract.md) |
| `--country NAME` | [artists](artists.md) |
| `--identify` | [fetch](fetch.md) |
| `--credits` | [fetch](fetch.md) |
| `--add` | [credit](credit.md) |
| `--artist-id MBID` | [credit](credit.md) |
| `--instrument NAME` | [credit](credit.md) |
| `--recordings` | [fetch](fetch.md) |
| `--lang CODE` | [fetch](fetch.md) |
| `--portraits` | [fetch](fetch.md) |
| `--logos` | [fetch](fetch.md) |
| `--fanart` | [fetch](fetch.md) |
| `--no-logo` | [fetch](fetch.md) |
| `--no-label-logo` | [fetch](fetch.md) |
| `--no-portrait` | [fetch](fetch.md) |
| `--no-background` | [fetch](fetch.md) |
| `--no-banner` | [fetch](fetch.md) |
| `--no-album-cover` | [fetch](fetch.md) |
| `--no-cdart` | [fetch](fetch.md) |
| `--banners` | [fetch](fetch.md) |
| `--labels` | [fetch](fetch.md) |
| `--discogs` | [fetch](fetch.md) |
| `--online` | [label](label.md) |
| `--offline` | [label](label.md) |
| `--accept ID` | [review](review.md) |
| `--reject ID` | [review](review.md) |
| `--undo ID` | [credit](credit.md), [review](review.md) |
| `--interactive` | [review](review.md) |
| `--graph` | [export](export.md) |
| `--normalize off\|track\|album` | [play](play.md) |
| `--bass DB` | [play](play.md) |
| `--treble DB` | [play](play.md) |
| `--protocol PROTOCOL` | [devices](devices.md), [cast](cast.md) |
| `--device TARGET` | [devices](devices.md), [cast](cast.md) |
| `--device-volume 0..100` | [cast](cast.md) |
| `--device-certificate SHA256` | [cast](cast.md) |
| `--original` | [cast](cast.md) |
| `--password-stdin` | [accounts](accounts.md) |
| `--bind IP` | [serve](serve.md), [devices](devices.md), [cast](cast.md) |
| `--tls-cert FILE` | [serve](serve.md) |
| `--tls-key FILE` | [serve](serve.md) |
| `--authority HOST:PORT` | [serve](serve.md) |
| `--decode-test` | [check](check.md) |
| `--missing` | [fingerprint](fingerprint.md) |
| `--credit-ref REF` | [fetch](fetch.md) |
| `--dsp-profile FILE` | [play](play.md), [presets](presets.md), [cast](cast.md) |
| `--spectrum-settings FILE` | [spectrum](spectrum.md) |
| `--lyrics-choice ID` | [fetch](fetch.md) |
| `--lyrics-track REF` | [fetch](fetch.md) |
| `--dsp-preset ID` | [play](play.md) |
| `--playback POLICY` | [play](play.md) |
| `--output-device ID` | [play](play.md) |
| `--dsd-output pcm\|dop` | [play](play.md) |
| `--list-devices` | [play](play.md) |
| `--seek TIME` | [play](play.md) |
| `--repeat off\|one\|all` | [play](play.md) |
| `--shuffle off\|random\|smart` | [play](play.md) |
| `--seed U64` | [play](play.md) |
