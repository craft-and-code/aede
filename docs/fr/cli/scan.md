# scan — Indexer la musique

scan parcourt récursivement les fichiers audio pris en charge, construit le graphe depuis leurs tags et enregistre le catalogue dans le dossier de données. Le premier scan exige au moins un dossier musical lisible. Sans argument, les scans suivants reprennent les dossiers suivis. Un dossier ajouté ensuite complète cette liste.

Le scan normal réutilise les fichiers inchangés. --full relit les métadonnées tout en gardant les dossiers suivis. --replace exige au moins un dossier nommé et conserve seulement ceux fournis dans cet appel : donner tous ceux à garder. Les exclusions restent appliquées. Un disque suivi débranché est signalé et ses anciennes entrées sont conservées pendant le scan des autres racines. Un nouveau dossier indisponible est refusé ; retirer volontairement une racine retire ses entrées.

Ajouter un dossier parent conserve un sous-dossier explicitement suivi si le scan du parent ne peut pas l’atteindre, par exemple s’il est indisponible ou si le parcours ordinaire ignore un lien symbolique sur son chemin.

Un sous-dossier nommé explicitement peut être scanné même si son dossier parent ne peut pas être listé. Si la liste du sous-dossier est complète, le scan peut détecter les fichiers qui en ont été retirés. Les entrées des dossiers voisins illisibles sont conservées.

Le résumé indique fichiers, albums, artistes et problèmes de lecture. Un scan réussi produit un index, pas un verdict d’intégrité audio. Les rapports FlacCompagnon présents sont rattachés aux fichiers correspondants ; les fichiers modifiés rendent leurs anciennes conclusions obsolètes. L’audio et ses tags restent intacts.

Le résumé du terminal distingue le nombre de rapports lus pendant le scan du nombre d’analyses dans le catalogue obtenu, qui inclut les résultats conservés des imports précédents.

Un catalogue dans un format plus récent que la version d’Aède utilisée est refusé avant le scan, y compris avec `--dry-run`, `--full` ou `--replace`. Utilisez une version qui prend en charge ce format.

Le scan et son aperçu lisent les règles de classement des artistes enregistrées. Si le document personnel est illisible, la commande s’arrête en indiquant son chemin.

En l’absence de tag titre, le titre provient du nom du fichier. Un numéro de piste initial est reconnu quand un à trois chiffres sont seuls ou suivis d’une espace, d’un tiret, d’un point ou d’un trait de soulignement. `01 - Intro.flac` devient `Intro`. `100gecs.flac` et `2024 - Retrospective.flac` gardent leur préfixe numérique. Les tags explicites restent prioritaires.

Pour chaque piste, le scan parcourt dans l’ordre toutes les valeurs de la date d’origine avant de consulter le tag de date. La première valeur qui fournit une année exploitable est retenue. Les pistes audio contenues dans une image disque utilisent leurs propres tags. Un scan normal applique ces règles de date et de nommage même lorsque les métadonnées des fichiers sont réutilisées.

Les albums aux titres composés de signes différents, comme `!!!` et `???`, restent distincts même si leur artiste et leur dossier sont identiques. Un scan normal sépare les albums auparavant fusionnés et conserve l’ancienne référence pour le titre qu’affichait le catalogue précédent.

Les fichiers relus, y compris après leur réintroduction dans un catalogue existant, retrouvent les verdicts d’intégrité natifs et les empreintes acoustiques conservés si leur chemin, leur taille et leur horodatage complet de modification correspondent encore. Les analyses importées gardent les chemins déjà réassociés et la priorité de leurs dates de mesure.

Lorsque les informations précédentes des programmes sont disponibles, la récupération d’une empreinte vérifie aussi leurs durées et l’identité des membres d’image. Une actualisation qui change ces faits ne peut pas restaurer une empreinte obsolète depuis le magasin séparé de conclusions, y compris avec `--full`. Les verdicts d’intégrité des octets inchangés conservent leur règle distincte d’identité physique.

Les paroles voisines acceptent le suffixe `.lrc` sans distinction de casse ASCII et conservent le nom réellement parcouru, même lorsque les métadonnées audio sont réutilisées. Si plusieurs variantes du suffixe coexistent, le nom exactement en minuscules est prioritaire ; sinon l’ordre natif trié des chemins décide.

Le rapport de scan et `--dry-run` signalent aussi les changements de métadonnées indexées, notamment les chemins des paroles et pochettes associées, les tags audio actualisés et les sélections CUE APE, lorsque l’horodatage et la taille du fichier audio restent identiques.

Les noms de pochette exacts comme `cover.jpg`, `folder.png` et `front.jpg` sont prioritaires sur les variantes comme `cover-back.jpg`. Un scan ordinaire actualise la pochette en réutilisant les métadonnées audio en cache.

Pour une édition sur plusieurs disques, le scan peut actualiser ou retirer la pochette située dans un dossier accessible même si un autre disque est indisponible. Une pochette en cache située dans un dossier indisponible peut être conservée.

L’indicateur de pochette intégrée compte les images stockées dans le fichier. Le scan ignore les simples liens, ainsi que les champs d’image vides ou illisibles. Utilisez `scan --full` pour actualiser les indicateurs conservés par les scans précédents.

Un en-tête MP4 qui indique une durée indéfinie ou utilise une version non prise en charge laisse la durée inconnue. Le scan actualise automatiquement les métadonnées MP4 accessibles provenant d’anciens scans.

## Images APE accompagnées d’un CUE

Un fichier CUE en UTF-8 placé à côté d’un APE stéréo 16 bits à 44,1 kHz permet d’indexer les pistes d’un même disque. La ligne `FILE` désigne le nom exact de l’APE dans le même dossier. Chaque `INDEX 01` fixe le début d’une piste. La piste suivante ou la fin de l’image fixe sa limite. Le CUE fournit les titres, les interprètes, la date et le genre lorsqu’ils sont renseignés. Les feuilles multi-fichiers et les autres formats gardent leur comportement de scan habituel. Une feuille APE invalide ou ambiguë laisse le fichier physique dans le catalogue et peut donner lieu à un diagnostic de scan.

Le scan incrémental prend en compte les ajouts, les modifications et les suppressions du CUE. Chaque piste conserve sa référence propre et se lit directement dans l’APE, avec des positions relatives à cette piste. La préparation automatique du niveau album conserve le niveau de l’enregistrement en attendant une mesure propre à ces intervalles. Un M3U contenant uniquement des chemins et un export individuel du fichier original ne représentent pas une piste délimitée par un CUE. Les catalogues qui contiennent ces pistes utilisent le format 4 et exigent un moteur Aède compatible.

Si une feuille déjà indexée est temporairement illisible, le scan signale l’erreur et conserve ses pistes tant que la taille et l’horodatage précis du fichier APE correspondent et qu’aucune autre feuille ne le décrit.

L’indexation du CUE vérifie la taille de l’APE et la précision d’horodatage fournie par le système de fichiers. Un APE modifié pendant cette étape est signalé, afin de ne pas rattacher les limites des pistes à une autre version du fichier.

Le FLAC natif exige un bloc STREAMINFO initial complet et une chaîne de métadonnées correctement terminée. Les conteneurs AIFF et AIFC exigent un bloc de description audio complet. Utilisez `scan --full` pour revérifier les fichiers déjà présents dans un ancien catalogue.

Un débit estimé hors de la plage représentable reste inconnu. Utilisez `scan --full` pour actualiser les anciennes estimations.

Les rapports d’analyse reconnus mais illisibles ou impossibles à importer figurent dans les erreurs par chemin. Le scan se poursuit avec les autres fichiers audio et rapports.

## Syntaxe et arguments

```text
aede scan [folder…]
```

Zéro ou plusieurs chemins de dossiers musicaux existants ; --replace en exige au moins un. Entourer de guillemets les chemins contenant des espaces.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--dry-run` | Afficher ajouts, changements, suppressions et chemins illisibles, sans enregistrer catalogue, racines ou données personnelles. Les métadonnées peuvent être lues pour préparer le résultat. |
| `--json / -j` | Produire le même bilan structuré, lors d’une prévision ou d’un scan réel. |
| `--full` | Relire les tags au lieu de réutiliser les fichiers inchangés ; garder racines et magasins séparés. |
| `--threads N` | Nombre de traitements parallèles. Un entier positif fixe ce nombre ; 0 le choisit automatiquement. La copie simple utilise un traitement par défaut. |
| `--replace` | Garder seulement les dossiers explicitement fournis à ce scan ; au moins un est obligatoire. Les exclusions existantes restent. |
| `--follow-symlinks` | Lors du scan, suivre les liens symboliques vers des fichiers ou dossiers. Sans cette option, ils ne sont pas suivis. |
| `--include-hidden` | Inclure les fichiers et dossiers cachés lors du scan ; ils sont ignorés par défaut. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede scan "$HOME/Music"
aede scan "/Volumes/Archive musicale"
aede scan
aede scan --full
aede scan --dry-run --json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[roots](roots.md), [check](check.md), [analyze](analyze.md).

Guide détaillé existant : [library.md](../../library.md).

Un sous-dossier inaccessible conserve ses entrées déjà connues, même avec --full, et une erreur de lecture est signalée. Les horodatages précis sont utilisés lorsque le système les fournit ; un ancien catalogue sans cette précision est relu une fois. Une date indisponible ou antérieure à 1970 ne prouve pas que les octets sont inchangés : le fichier est relu à chaque scan et les conclusions ne sont pas rattachées sur le seul zéro de remplacement. Une date exactement à l’époque avec précision explicite reste utilisable. Ce refus lors de la lecture n’efface pas les conclusions conservées. Le JSON contient dry_run, roots, added, changed, removed, unreadable et counts ; preserved compte les entrées conservées des chemins inaccessibles.

Seuls les fichiers réguliers sont ouverts : un fichier spécial portant une extension audio ne peut pas bloquer le scan. Les chemins non représentables en UTF-8 sont signalés et ignorés ; les racines non UTF-8 sont refusées. Avec --follow-symlinks, les alias sont choisis dans un ordre natif déterministe. Un fichier changé ou remplacé pendant la lecture est signalé comme temporairement illisible et son entrée connue est conservée.
