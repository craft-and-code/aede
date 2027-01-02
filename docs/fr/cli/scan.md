# scan — Indexer la musique

scan parcourt récursivement les fichiers audio pris en charge, construit le graphe depuis leurs tags et enregistre le catalogue dans le dossier de données. Le premier scan exige au moins un dossier musical lisible. Sans argument, les scans suivants reprennent les dossiers suivis. Un dossier ajouté ensuite complète cette liste.

Le scan normal réutilise les fichiers inchangés. --full relit les métadonnées tout en gardant les dossiers suivis. --replace exige au moins un dossier nommé et conserve seulement ceux fournis dans cet appel : donner tous ceux à garder. Les exclusions restent appliquées. Un disque suivi débranché est signalé et ses anciennes entrées sont conservées pendant le scan des autres racines. Un nouveau dossier indisponible est refusé ; retirer volontairement une racine retire ses entrées.

Lorsqu’un chemin fourni contient `..`, Aède vérifie les dossiers qu’il traverse. Un composant absent ou un fichier ordinaire avant `..` entraîne un refus avant tout enregistrement.

Le scan conserve la pochette déjà associée si l’image est temporairement illisible et qu’il ne trouve aucun remplacement dans le même dossier. Cela vaut aussi quand l’audio reste lisible. Une suppression confirmée retire l’association.

Quand le scan suit les liens symboliques, il conserve aussi les pistes déjà indexées sur un volume déclaré indisponible en dehors de l’arborescence suivie. Cela couvre les points de montage disparus sous un lien suivi.

Quand plusieurs alias mènent au même dossier externe, le scan conserve les anciens chemins des entrées en cache sur un volume déclaré indisponible, même si le parcours passe par un autre alias en premier.

Avec `--follow-symlinks`, le scan peut importer un rapport JSON FlacCompagnon via un lien symbolique. Plusieurs liens vers le même rapport comptent pour un seul import. En cas d’erreur, le scan indique le premier chemin correspondant dans l’ordre du parcours.

Lorsque l’hôte signale explicitement un alias comme indisponible, le scan conserve les entrées en cache sous le chemin déclaré et le chemin résolu dans les racines sélectionnées. Cela vaut aussi quand ce scan ignore les liens symboliques.

Ajouter un dossier parent conserve un sous-dossier explicitement suivi si le scan du parent ne peut pas l’atteindre, par exemple s’il est indisponible ou si le parcours ordinaire ignore un lien symbolique sur son chemin.

Un sous-dossier signalé comme indisponible par l’hôte reste surveillé même si son point de montage est accessible. Si un fichier occupe ce point de montage, le scan l’ignore tant que le volume est signalé indisponible, y compris lorsqu’un lien symbolique mène au dossier parent.

Un sous-dossier nommé explicitement peut être scanné même si son dossier parent ne peut pas être listé. Si la liste du sous-dossier est complète, le scan peut détecter les fichiers qui en ont été retirés. Les entrées des dossiers voisins illisibles sont conservées.

Le choix d’inclure ou d’ignorer les éléments cachés s’applique aux entrées conservées depuis le cache et aux signalements d’indisponibilité. Un sous-dossier caché hors du périmètre du scan est ignoré sans avertissement. Un dossier caché explicitement suivi conserve ses fichiers visibles.

Le résumé indique fichiers, albums, artistes et problèmes de lecture. Un scan réussi produit un index, pas un verdict d’intégrité audio. Les rapports FlacCompagnon présents sont rattachés aux fichiers correspondants ; les fichiers modifiés rendent leurs anciennes conclusions obsolètes. L’audio et ses tags restent intacts.

Un chemin nouvellement catalogué reçoit la date de son premier scan si l’horloge fournit une valeur exploitable. Les scans suivants conservent cette date. Une date absente ou un ancien horodatage à zéro reste inconnu dans la navigation par date d’ajout.

Le résumé du terminal distingue le nombre de rapports lus pendant le scan du nombre d’analyses dans le catalogue obtenu, qui inclut les résultats conservés des imports précédents.

Un catalogue dans un format plus récent que la version d’Aède utilisée est refusé avant le scan, y compris avec `--dry-run`, `--full` ou `--replace`. Utilisez une version qui prend en charge ce format.

Le scan et son aperçu lisent les règles de classement des artistes enregistrées. Si le document personnel est illisible, la commande s’arrête en indiquant son chemin.

Aède prépare le catalogue de remplacement avant de publier les conclusions du scan. Si la préparation échoue, par exemple parce qu’un lecteur SQLite maintient la session WAL ouverte, les anciennes conclusions restent en place. Le catalogue et les conclusions restent dans des fichiers distincts.

En l’absence de tag titre, le titre provient du nom du fichier. Un numéro de piste initial est reconnu quand un à trois chiffres sont seuls ou suivis d’une espace, d’un tiret, d’un point ou d’un trait de soulignement. `01 - Intro.flac` devient `Intro`. `100gecs.flac` et `2024 - Retrospective.flac` gardent leur préfixe numérique. Les tags explicites restent prioritaires.

Pour les titres de piste et d’album, Aède retient la première valeur non vide, même si les tags bruts proviennent du cache. `doctor` signale un titre de piste manquant lorsque son affichage vient du nom du fichier. Pour les numéros de piste et de disque, la première position lisible l’emporte sur le nom du fichier ou du dossier. Une valeur qui fournit seulement le total ne masque pas une position valide située plus loin dans le même tag.

Pour chaque piste, le scan parcourt dans l’ordre toutes les valeurs de la date d’origine avant de consulter le tag de date. La première valeur qui fournit une année exploitable est retenue. Les pistes audio contenues dans une image disque utilisent leurs propres tags. Un scan normal applique ces règles de date et de nommage même lorsque les métadonnées des fichiers sont réutilisées.

Pour les pistes APE indexées à partir d’un fichier CUE, une date `REM DATE` exploitable reste prioritaire. À défaut, Aède consulte la date d’origine de l’APE, puis son tag de date. Cette règle s’applique aussi à la décennie de l’album dans `stats`.

Si l’APE devient temporairement illisible pendant le contrôle d’une feuille CUE déjà lue, le scan signale l’erreur et conserve les pistes de cette même feuille à condition que l’état de l’audio relevé plus tôt pendant le scan corresponde au catalogue.

L’année doit former un nombre entier de quatre chiffres ou ouvrir une date compacte telle que `195908` ou `19590817`. Un nombre plus long, comme un horodatage Unix, ne peut pas fournir une année prise au milieu de ses chiffres.

Quand plusieurs pistes partagent un identifiant MusicBrainz d’enregistrement, celui-ci garde le premier ISRC renseigné dans l’ordre du scan, même si la première piste n’en a pas. Une œuvre qui porte un identifiant MusicBrainz prend le premier titre déclaré dans le tag d’œuvre correspondant. Dans un medley, chaque titre s’applique uniquement à l’œuvre de même position. Un scan ordinaire reconstruit ces champs à partir des tags conservés.

Un identifiant d’enregistrement vide dans les tags conservés laisse la piste rattachée à son enregistrement local, sauf si une valeur suivante du même tag fournit un identifiant. Les noms et identifiants de labels vides gardent leur position. Un nom vide ne crée aucun label et un identifiant vide laisse le label correspondant sans identifiant jusqu’à ce qu’une valeur exploitable soit disponible.

Les titres et identifiants d’œuvres conservent leurs positions, même lorsqu’une valeur est vide ou répétée. En ID3, les chaînes UTF‑16 sans marqueur d’ordre des octets reprennent celui de la chaîne précédente dans le même champ. Utilisez `scan --full` pour actualiser les métadonnées lues avant ces corrections.

Les albums aux titres composés de signes différents, comme `!!!` et `???`, restent distincts même si leur artiste et leur dossier sont identiques. Un scan normal sépare les albums auparavant fusionnés et conserve l’ancienne référence pour le titre qu’affichait le catalogue précédent.

Les fichiers relus, y compris après leur réintroduction dans un catalogue existant, retrouvent les verdicts d’intégrité natifs et les empreintes acoustiques conservés si leur chemin, leur taille et leur horodatage complet de modification correspondent encore. Les analyses importées gardent les chemins déjà réassociés et la priorité de leurs dates de mesure.

Lorsque les informations précédentes des programmes sont disponibles, la récupération d’une empreinte vérifie aussi leurs durées et l’identité des membres d’image. Une actualisation qui change ces faits ne peut pas restaurer une empreinte obsolète depuis le magasin séparé de conclusions, y compris avec `--full`. Les verdicts d’intégrité des octets inchangés conservent leur règle distincte d’identité physique.

Les paroles voisines acceptent le suffixe `.lrc` sans distinction de casse ASCII et conservent le nom réellement parcouru, même lorsque les métadonnées audio sont réutilisées. Si plusieurs variantes du suffixe coexistent, le nom exactement en minuscules est prioritaire ; sinon l’ordre natif trié des chemins décide.

Le scan actualise ou retire le lien vers les paroles lorsqu’il peut vérifier le fichier `.lrc`, même si l’audio associé est temporairement indisponible. Lorsque le parcours ne peut pas vérifier un fichier de paroles déjà associé, son chemin reste au catalogue jusqu’à ce qu’il soit possible de le contrôler.

Le rapport de scan et `--dry-run` signalent aussi les changements de métadonnées indexées, notamment les chemins des paroles et pochettes associées, les tags audio actualisés et les sélections CUE APE, lorsque l’horodatage et la taille du fichier audio restent identiques.

Les noms de pochette exacts comme `cover.jpg`, `folder.png` et `front.jpg` sont prioritaires sur les variantes comme `cover-back.jpg`. Un scan ordinaire actualise la pochette en réutilisant les métadonnées audio en cache.

La recherche directe de pochette et le scan par défaut sélectionnent les fichiers image ordinaires. Un scan configuré pour suivre les liens symboliques peut aussi sélectionner des pochettes liées.

Pour une édition sur plusieurs disques, le scan peut actualiser ou retirer la pochette située dans un dossier accessible même si un autre disque est indisponible. Une pochette en cache située dans un dossier indisponible peut être conservée.

L’indicateur de pochette intégrée compte les images stockées dans le fichier. Le scan ignore les simples liens, ainsi que les champs d’image vides ou illisibles. Utilisez `scan --full` pour actualiser les indicateurs conservés par les scans précédents.

Un en-tête MP4 qui indique une durée indéfinie ou utilise une version non prise en charge laisse la durée inconnue. Le scan actualise automatiquement les métadonnées MP4 accessibles provenant d’anciens scans.

Le codec d’un MP4 sans description audio exploitable reste inconnu. Le premier scan ordinaire après ce correctif relit les entrées MP4 en cache marquées AAC, y compris les pistes d’images disque.

Les champs de texte personnalisés ID3 doivent avoir une description non vide. Les champs sans description sont ignorés entièrement. Utilisez `scan --full` pour actualiser les tags déjà mis en cache par un ancien lecteur.

## Images APE accompagnées d’un CUE

Un fichier CUE en UTF-8 placé à côté d’un APE stéréo 16 bits à 44,1 kHz permet d’indexer les pistes d’un même disque. La ligne `FILE` désigne le nom exact de l’APE dans le même dossier. Chaque `INDEX 01` fixe le début d’une piste. La piste suivante ou la fin de l’image fixe sa limite. Le CUE fournit les titres, les interprètes, la date et le genre lorsqu’ils sont renseignés. Les feuilles qui visent un autre format ou qui comportent plusieurs entrées `FILE` sont ignorées avant la validation des métadonnées des pistes. Une feuille APE invalide ou ambiguë laisse le fichier physique dans le catalogue et peut donner lieu à un diagnostic de scan.

Si le CUE ne désigne aucun interprète pour l’album, Aède reprend les artistes d’album de l’APE ou, à défaut, ses artistes de piste. Chaque artiste garde son propre crédit. Une directive `PERFORMER` propre à une piste reste prioritaire pour cette piste.

Le scan incrémental prend en compte les ajouts, les modifications et les suppressions du CUE. Chaque piste conserve sa référence propre et se lit directement dans l’APE, avec des positions relatives à cette piste. La préparation automatique du niveau album conserve le niveau de l’enregistrement en attendant une mesure propre à ces intervalles. Un M3U contenant uniquement des chemins et un export individuel du fichier original ne représentent pas une piste délimitée par un CUE. Les catalogues qui contiennent ces pistes utilisent le format 4 et exigent un moteur Aède compatible.

Les pistes sans titre s’affichent sous le nom `Track N`. Les labels hérités du fichier APE conservent leurs identifiants MusicBrainz respectifs, même si certains labels n’en ont pas.

Le numéro validé dans le CUE détermine la position de la piste au catalogue, même si les tags conservés n’indiquent aucun numéro ou en indiquent un autre. Les tags bruts restent disponibles tels qu’ils ont été lus.

Si une feuille déjà indexée est temporairement illisible, le scan signale l’erreur et conserve ses pistes tant que la taille et l’horodatage précis du fichier APE correspondent et qu’aucune autre feuille ne le décrit. Cette règle vaut aussi quand le parcours ne peut pas atteindre la feuille. Un scan complet ultérieur peut confirmer sa suppression.

L’indexation du CUE vérifie la taille de l’APE et la précision d’horodatage fournie par le système de fichiers. Un APE modifié pendant cette étape est signalé, afin de ne pas rattacher les limites des pistes à une autre version du fichier.

Avec `--follow-symlinks`, un lien vers un CUE placé à côté de l’APE peut aussi être indexé. La ligne `FILE` désigne toujours l’APE à côté du lien. La lecture revérifie son nom et les limites indexées.

Le FLAC natif exige un bloc STREAMINFO initial complet et une chaîne de métadonnées correctement terminée. Les conteneurs AIFF et AIFC exigent un bloc de description audio complet. Utilisez `scan --full` pour revérifier les fichiers déjà présents dans un ancien catalogue.

Un débit estimé hors de la plage représentable reste inconnu. Utilisez `scan --full` pour actualiser les anciennes estimations.

Les rapports d’analyse reconnus mais illisibles ou impossibles à importer figurent dans les erreurs par chemin. Le scan se poursuit avec les autres fichiers audio et rapports.

## Films de concert

Un film de concert est une seule piste. Avec `experimental-ac3`, un administrateur peut présenter un film Matroska, MP4 ou M4V compatible par chapitres depuis un client prenant en charge `film_chapters_v1`. Le scan suivant applique ce choix. Ses notes, commentaires et playlists restent attachés à la longue piste et reviennent avec elle si le choix est annulé. Un film dont les chapitres ne peuvent plus être lus reste une seule piste, et le scan en indique la raison.

## Dossiers Blu-ray

<div id="blu-ray-folders" data-legacy-anchor></div>

Un dossier de disque déchiffré contenant `BDMV` devient un album. Les chapitres de chaque playlist d’au moins une minute deviennent des pistes. Les menus, les boucles, les programmes répétés et la copie `BACKUP` sont écartés. Quand un disque contient plusieurs programmes, chacun reçoit son propre numéro de disque.

Les disques ne nomment généralement ni leurs chapitres ni leurs interprètes, et Aède ne les devine pas : les pistes s’affichent sous le nom `Track N`, l’album prend le nom du dossier qui contient `BDMV` et l’artiste reste inconnu. Une image de pochette placée dans ce dossier sert à l’album. Un repère de chapitre situé dans les cinq dernières secondes n’est qu’un point de navigation : son audio reste rattaché à la piste précédente.

La lecture utilise le premier flux PCM linéaire stéréo ou, à défaut, le premier flux PCM. Un programme qui ne contient que de l’AC-3, du TrueHD ou du DTS figure dans les diagnostics du scan avec le nom des codecs trouvés. Aède ne déchiffre pas les disques. Les clips sont lus sur place et ne sont jamais modifiés.

La lecture et les déplacements respectent la position exacte des échantillons. Si un clip ou une playlist change, la lecture refuse l’ancienne sélection jusqu’au prochain scan. Un clip modifié sans sa playlist demande `scan --full`. Une playlist M3U de chemins et l’export individuel du fichier d’origine ne peuvent pas représenter un chapitre. Les catalogues qui contiennent des chapitres utilisent le format 5 et demandent un moteur Aède compatible.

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

Seuls les fichiers réguliers sont ouverts : un fichier spécial portant une extension audio ne peut pas bloquer le scan. Les chemins non représentables en UTF-8 sont signalés et ignorés ; les racines non UTF-8 sont refusées. Avec --follow-symlinks, les alias sont choisis dans un ordre natif déterministe. Si un fichier disparaît après sa découverte ou change pendant la lecture de ses métadonnées, le scan le signale comme temporairement illisible et conserve son entrée. Un parcours complet ultérieur peut confirmer sa disparition.

Le lecteur de métadonnées utilisé pour les formats comme APE et WavPack travaille sur le fichier audio déjà ouvert. Une erreur de lecture temporaire conserve l’entrée déjà indexée. Les signatures inconnues et les fichiers tronqués suivent les règles habituelles d’erreur de format.
