# notes — Parcourir, exporter, importer ou rattacher ses données

notes liste les notes et peut filtrer les entités portant --tag ÉTIQUETTE. CSV/JSON exportent les lignes montrées, pagination incluse. --export écrit plutôt le document personnel portable complet ; --import le fusionne avec les données actuelles sans vider le magasin.

`notes --export` et `notes --import` fonctionnent aussi en l’absence de catalogue, par exemple après une réinitialisation ou avant le premier scan. Les références qui ne peuvent pas encore être résolues sont conservées pour un rattachement ultérieur.

`--tag` compare littéralement les étiquettes composées uniquement de signes ou de symboles, y compris avec `notes --waiting`. Pour celles qui contiennent des lettres ou des chiffres, la casse et les accents sont ignorés.

Si l’identifiant d’une playlist importée appartient déjà à un autre propriétaire, Aède conserve la playlist locale et son propriétaire. Les autres entrées compatibles peuvent être importées.

En conflit, la note la plus récente gagne et les remplacements sont signalés ; le plus grand compteur d’écoutes est conservé. Importer deux fois le même fichier n’ajoute rien, même après un déplacement de fichier démontré. Les références importées sont rapprochées avant fusion, avec les mêmes contrôles d’identité et d’ambiguïté ; un rattachement de piste annulé dans l’import ou le magasin actuel bloque toujours le déplacement déduit des preuves. L’export dépasse le simple texte Markdown car il garde la structure d’annotation permettant le rattachement.

Si l’horloge système recule, une annotation modifiée conserve sa dernière date connue. Une ancienne copie de la note, de la note chiffrée, du favori ou de l’annotation de relation ne peut alors pas écraser cette modification à l’import.

note TYPE NOM lit/écrit une note précise ; backup sauvegarde l’ensemble des données ; rules les décisions reproductibles de sources/graphe. Garder les exports privés : notes et références peuvent être personnelles. L’import utilise la même limite de 64 Mio d’octets bruts et la même validation que le magasin personnel, espaces compris. Sa représentation persistante normalisée doit aussi tenir dans cette limite, y compris les valeurs par défaut ajoutées aux anciens documents ; un dépassement refuse l’import sans remplacer les données actuelles.

Une modification du document personnel détectée pendant sa lecture interrompt l’opération avant toute fusion ou sauvegarde. Relancez l’opération une fois le fichier stabilisé.

`notes --import` lit directement le fichier JSON portable indiqué, y compris un fichier nommé `user.json` placé à côté d’une base SQLite.

Les fichiers personnels JSON et `notes --import` refusent les clés en double à tous les niveaux, y compris les graphies échappées équivalentes. Les données existantes sont conservées pour récupération.

La lecture des annotations refuse les notes, étiquettes, favoris, notes chiffrées et dates non nulles dont le type est invalide, avant qu’une modification ou un import puisse remplacer les données actuelles. Les étiquettes doivent être des chaînes ; les dates, des entiers non signés ; les notes chiffrées doivent tenir dans leur type entier stocké. Les valeurs absentes/nulles des anciens documents et le bornage existant des notes entre 1 et 5 restent compatibles. Le même contrôle protège les notes de relations dans les paquets de règles ; les champs supplémentaires inconnus conservent leur compatibilité existante.

Chaque annotation exige une référence d’entité ou de relation lisible. Si la référence manque ou est illisible, le document est refusé. Une référence valide vers une entité ou une relation absente du catalogue reste disponible pour un rattachement ultérieur.

Les collections enregistrées exigent aussi des entiers non signés pour `created_at` et `updated_at` lorsque ces champs sont présents et non nuls. Une date invalide refuse le document personnel ou le paquet de règles avant fusion, en conservant l’entrée originale et les données actuelles. Les anciennes dates absentes/nulles et les dates explicitement à zéro conservent leurs valeurs par défaut et l’identité des collections.

Les imports personnels complets valident aussi les preuves d’écoute natives ; voir [la lecture de l’historique](history.md). Une entrée de rattachement invalide ou une copie d’annulation illisible refuse le document personnel, au lieu de supprimer sa preuve d’audit ou d’annulation. Les identifiants d’origine et dates d’annulation non nuls doivent être des entiers non signés. Les anciens replis d’identifiant absent/nul/zéro, les dates d’annulation à zéro et les rattachements valides, annulés ou non, gardent leur comportement. Corriger le document original conservé ou récupérer une sauvegarde personnelle lisible avant de réessayer.

Chaque rattachement possède un identifiant local unique. Un document contenant deux fois le même identifiant local est refusé pour que l’annulation désigne une seule entrée. L’import de documents valides distincts peut toujours réattribuer les identifiants en conflit. Si l’import signale l’annulation d’un rattachement déjà connu, Aède la conserve dans son historique sans la rejouer sur les données locales.

Le déplacement automatique d’une référence de piste exige des preuves d’identité concordantes, dont les tags d’artiste et d’artiste d’album au singulier comme au pluriel. Une ancienne preuve incomplète ne démontre pas un déplacement : la référence reste en attente jusqu’à concordance ou rattachement explicite. Une réconciliation au chemin d’origine actualise les preuves avant un déplacement ultérieur.

Si le catalogue ne fournit pas d’empreinte au chemin d’origine et que les autres preuves concordent, Aède conserve l’empreinte déjà enregistrée pour ce fichier. Un déplacement automatique ultérieur exige toujours une empreinte correspondante.

Aède ne conserve qu’une copie des preuves de déplacement identiques pour un même chemin. Si les preuves se contredisent pour ce chemin, la lecture ou l’import s’arrête et le document d’origine est préservé.

## Syntaxe et arguments

```text
aede notes
```

Aucun argument positionnel ; --import fournit un JSON personnel portable.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--csv` | Produire un tableau CSV de ce résultat pour un tableur ; choisir un seul format de sortie. |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |
| `--separator ";" / --separator tab` | Uniquement avec --csv : virgule par défaut, un caractère comme ;, ou tab pour des tabulations. Entourer ; de guillemets dans le terminal. |
| `--waiting` | Lister les références personnelles sans cible actuelle, écoutes, relations, playlists et files client enregistrées comprises. |
| `--relink REFERENCE --to TYPE:NOM` | Rattacher explicitement une référence en attente à une cible existante de même type ; accepter un nom unique ou une référence exacte, refuser ambiguïtés et conflits. |
| `--dry-run` | Prévoir un rattachement ou son annulation sans modifier les données. |
| `--relinks` | Lister les décisions de rattachement et leurs identifiants. |
| `--undo-relink ID` | Annuler un rattachement inchangé ; refuser les modifications ultérieures et conflits. |
| `--export` | Écrire le document personnel portable complet, pas seulement les notes paginées. |
| `--import FILE` | Fusionner un export personnel JSON compatible : note récente et compteur maximal conservés ; import identique sans doublon. |
| `--tag LABEL[,LABEL]` | Avec notes/relations, filtrer une étiquette personnelle ; avec relation, ajouter les étiquettes séparées par des virgules, ou les retirer avec --remove. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede notes --tag jazz
aede notes --export --output personal.json
aede notes --import personal.json
aede notes --waiting
aede notes --relink "track:/old/01.flac" --to "track:So What" --dry-run
aede notes --relinks
aede notes --undo-relink 1
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

Copier la référence source exacte depuis --waiting. --to accepte type:nom, par exemple "album:Legion", ou une référence exacte ; entourer de guillemets les valeurs contenant des espaces. Une annulation conserve le texte original et empêche le rattachement automatique ultérieur de cette ancienne piste. --dry-run exige --relink ou --undo-relink ; les modes import/export, attente, historique et rattachement sont distincts. Les filtres de liste sont refusés lors des écritures/exports. Les références en attente n’acceptent pas --search ; l’historique des rattachements n’accepte ni --tag ni --search.

Les lignes en attente et les résumés de rattachement/annulation comptent séparément les files client enregistrées : `client_queues` en JSON/CSV et « Client queues » dans le terminal. Une file compte une seule fois même si la piste absente s’y répète. Le rattachement met à jour ses entrées et son morceau courant ensemble, en conservant ordre, répétitions et position déclarée ; son annulation refuse les modifications ultérieures de la file. Ces opérations ne créent ni écoute ni compteur et ne démarrent aucune lecture.

## Pour continuer

[note](note.md), [backup](backup.md), [rules](rules.md).

Guide détaillé existant : [annotating.md](../../annotating.md).
