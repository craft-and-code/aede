# export — Exporter le catalogue et le graphe

export décrit tout le catalogue sans nom/filtre d’entité. Le format par défaut est le JSON structurel du catalogue, lu indépendamment du fichier des conclusions. --json rend ce choix explicite. --csv produit une ligne par album. --tracks exige --csv et produit une ligne par piste.

--graph crée un fichier JSON versionné aede-graph réunissant catalogue, conclusions, sources, informations personnelles, décisions et liens attribués matérialisés. Incompatible avec CSV, il garde la provenance. Utile pour inspecter le graphe ailleurs ; backup reste le format prévu pour restaurer.

L’export du graphe échoue si le magasin des conclusions, des sources ou des données personnelles est inaccessible, y compris si un lien symbolique pointe vers une cible indisponible. Un magasin absent donne une couche vide. Si le magasin de conclusions est absent, Aède reprend les conclusions intégrées au catalogue par les anciennes versions. L’export du catalogue seul reste disponible avec `aede export --json`.

Le sous-dossier `eac` des données Aède est réservé aux observations d’extraction conservées, y compris lorsqu’on y accède par un alias de dossier.

--output écrit dans le fichier choisi ; --separator concerne seulement CSV. Les exports peuvent inclure chemins absolus, textes et notes personnelles : examiner avant partage. Pour une sélection filtrée, utiliser albums/query/collection et leurs formats.

Les champs techniques d’une piste décrivent le programme sélectionné, y compris un morceau dans une image disque. Les résumés de format, fréquence et profondeur des albums combinent ces programmes. Chemins, tailles et intégrité décrivent les fichiers physiques sources ; chaque image partagée compte une seule fois dans la taille d’un album. Les tableaux bruts JSON/CSV des requêtes suivent les mêmes règles.

L’année d’une piste est tirée de ses propres tags lorsqu’ils contiennent une date exploitable, y compris pour un titre hors album. À défaut, l’année de l’album est utilisée. Une ligne d’album indique l’année de l’édition.

Une fréquence d’échantillonnage, une profondeur en bits, un nombre de canaux ou un débit à zéro représente une valeur indéterminée. La cellule de piste est vide en CSV et vaut `null` en JSON. Les résumés d’albums affichent seulement les fréquences et les profondeurs strictement positives. Chaque label, genre d’album et artiste principal de piste apparaît une seule fois, à sa première position enregistrée.

Si l’artiste d’album est inconnu, le champ est vide en CSV et vaut `null` en JSON. Les compilations identifiées sans artiste d’album nommé portent le libellé « Various Artists ».

Un codec non identifié laisse `lossless` vide en CSV et à `null` en JSON, y compris si un MP4 conserve un code de description audio non reconnu. Un album est marqué `false` dès qu’une piste est connue comme étant avec perte, et `true` si l’album contient des pistes et qu’elles sont toutes connues comme étant sans perte.

Les totaux de durée et d’octets des albums saturent à `u64::MAX` au lieu de revenir à zéro si la somme des mesures enregistrées dépasse cette plage. L’intégrité du tableau d’albums vaut `intact` seulement si chaque fichier sélectionné possède un verdict positif de contrôle du conteneur. Un mélange de fichiers contrôlés/non pris en charge, ou des rapports absents, donne `not_verified` ; tous non pris en charge donne `nothing_to_check`, et un verdict endommagé reste prioritaire. Ces libellés n’ajoutent pas une garantie de hash de l’audio décodé.

La durée d’un album est la somme des durées connues de ses pistes. Si l’album contient des pistes dont aucune durée n’est connue, la cellule reste vide en CSV et vaut `null` en JSON. Un album vide ou une durée mesurée à zéro donne toujours `0`.

Les tableaux bruts de résultats tels que `albums --json`, `query --json` et `collection --json` conservent exactement les cellules entières non signées sur 64 bits, y compris les totaux supérieurs à `2^53` et la valeur saturée `u64::MAX`. Leurs cellules numériques concordent avec le CSV ; les valeurs inconnues restent `null`, les indicateurs restent booléens et les textes conservent leurs caractères d’origine. Tris, pagination et écriture avec --output utilisent ce même rendu.

## Syntaxe et arguments

```text
aede export
```

Aucun argument positionnel ; choisir la sortie par options.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--csv` | Produire un tableau CSV de ce résultat pour un tableur ; choisir un seul format de sortie. |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--graph` | Exporter ensemble catalogue, conclusions/preuves, décisions, données personnelles et relations attribuées. Incompatible avec CSV. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |
| `--separator ";" / --separator tab` | Uniquement avec --csv : virgule par défaut, un caractère comme ;, ou tab pour des tabulations. Entourer ; de guillemets dans le terminal. |
| `--tracks` | Uniquement avec export --csv, produire une ligne par piste au lieu d’une ligne par album. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede export --output catalog.json
aede export --csv --tracks --output tracks.csv
aede export --graph --output graph.json
```

## Résultat et erreurs

Choisir un chemin de rapport distinct des stores actifs. Les exports refusent les données/verrous actifs, l’audio existant, les liens symboliques et cibles non ordinaires avant mutation, et remplacent atomiquement les rapports ordinaires ; voir la [référence des options](options.md).

Si une écriture échoue quand la sortie standard est redirigée vers un fichier, Aède signale l’erreur et renvoie un code d’échec. Utilisez `--output` pour remplacer atomiquement un fichier de rapport.

Si un lien vers un fichier d’état est cassé, son chemin et toute cible que l’on peut résoudre restent réservés. L’export JSON structurel reste possible vers un fichier indépendant.

Un chemin de sortie contenant `..` doit passer par des dossiers existants. Un composant absent ou un fichier ordinaire avant `..` entraîne un refus avant la création de dossiers. La même vérification s’applique aux destinations de sauvegarde données en argument.

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[backup](backup.md), [query](query.md), [relations](relations.md).

Guide détaillé existant : [commands.md](../../commands.md).
