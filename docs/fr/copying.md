
<div id="copying-taking-your-cdthèque-on-the-road" data-legacy-anchor></div>

# Copier la musique pour l’emporter

`aede copy` écrit une destination distincte : baladeur, carte ou disque, sans toucher aux originaux. L’arborescence est conservée relativement aux racines : sous une racine `Music`, `Music/Artist/Album/01.flac` devient `Artist/Album/01.flac` dans la destination. Aucun reclassement automatique depuis les tags.

```sh
aede copy /Volumes/Player --dry-run
aede copy /Volumes/Player --query "loved" --verify
aede copy /Volumes/Card --collection Road --verify
```

Le dossier de base doit déjà exister. `--query` emploie la [grammaire](../querying.md), `--collection` réévalue une collection. Choisir une seule option ; sans les deux, tout le catalogue. `loved` hérite des favoris d’album/artiste ; une note d’album demande `album.rating:>=4`.

<div id="packing-the-liner-notes-and-artwork" data-legacy-anchor></div>

## Images et fichiers annexes

| `--extras` | Contenu |
| --- | --- |
| `none` | Audio seul ; une image intégrée reste dans la copie non convertie |
| `cover` (défaut) | Pochette identifiée par le catalogue |
| `images` | Images à côté de l’audio |
| `all` | Annexes : journaux, CUE, rapports, etc. |

La pochette choisie évite d’embarquer automatiquement tous les gros spectrogrammes/livrets.

Les pistes sélectionnées hors des dossiers surveillés sont signalées et ignorées. Aède n’explore pas leurs dossiers pour chercher des annexes, de sorte qu’un ancien dossier indisponible ne bloque pas le reste de la copie.

Tous les modes de copie des annexes respectent les exclusions de fichiers et de dossiers, y compris si une pochette du catalogue mène à un dossier exclu par un lien. La recherche d’annexes avec `images` et `all` ignore aussi les fichiers et dossiers dont le nom commence par un point, notamment les caches de vignettes. Si le chemin d’un fichier annexe demandé ne peut pas être représenté en UTF-8, la copie s’arrête pendant la préparation.

La copie locale écarte aussi des annexes les magasins actifs, les sauvegardes de migration et les photos gérées par Aède. Les annexes ordinaires de l’album restent disponibles même si le dossier de données se trouve dans la bibliothèque.

Les plans de copie locale et en réseau signalent dès la préparation les annexes manquantes ou qui ne sont plus des fichiers ordinaires. Un véritable fichier vide figure toujours dans le plan avec une taille de zéro octet.

<div id="navigating-fragile-filesystems" data-legacy-anchor></div>

## Noms et systèmes de fichiers

Aède teste la destination pour ses restrictions et peut adapter caractères, fins de noms et noms de périphériques réservés. `--safe-names` force l’adaptation ; `--raw-names` conserve les caractères originaux et peut échouer. Les compteurs de collision restent applicables. Options incompatibles.

L’adaptation portable reconnaît les mots réservés avant le premier point, même avec plusieurs suffixes ou un suffixe long (`CON.foo.bar` devient `CON_.foo.bar`). Le raccourcissement à une frontière Unicode revérifie les espaces/points finaux et mots réservés qu’il peut exposer, en conservant la limite prudente de 255 octets par composant et les extensions reconnues.

L’adaptation couvre aussi les noms de console `CONIN$` et `CONOUT$`. Les espaces entre un nom réservé et le premier point ne le rendent pas ordinaire. Par exemple, `NUL .flac` devient `NUL_ .flac`. [Règles de nommage Windows de CPython](https://github.com/python/cpython/blob/main/Lib/ntpath.py)

Les noms réservés comprennent aussi `COM¹`, `COM²`, `COM³`, `LPT¹`, `LPT²` et `LPT³`, selon les [conventions de nommage Windows](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file). L’adaptation les protège avant les extensions et après raccourcissement, sans transformer les autres chiffres en exposant ou les noms ordinaires plus longs en périphériques. Les playlists de destination utilisent les chemins adaptés.

Les noms adaptés sont listés. Des compteurs déterministes distinguent les collisions de fichiers et de dossiers par une comparaison conservatrice des majuscules, accents composés/décomposés courants et ponctuation. Deux albums distincts ne sont pas fusionnés après adaptation. Une copie réelle teste aussi les chemins prévus dans un dossier isolé sur la destination ; les autres équivalences ou noms refusés entraînent une erreur avant de modifier les résultats réels.

L’export de membres d’images conserve la même séparation des dossiers que la copie de fichiers ordinaires. Deux images distinctes gardent leurs albums internes séparés, même si elles portent le même nom ou contiennent des dossiers de mêmes noms. Une image et un vrai dossier `<image>.files` gardent aussi des dossiers de sortie distincts, tout en partageant leur véritable dossier parent.

L’aperçu des renommages liste les changements de chemin et d’extension des fichiers audio d’une image, à partir de leur nom d’origine dans l’arborescence prévue sous `<image>.files`.

Sous Windows, les noms de destination contenant un deux-points sont refusés, y compris avec `--raw-names`. L’option `--safe-names` adapte ces noms, par exemple pour les fichiers d’une image issue d’un autre système de fichiers.

<div id="ensuring-it-arrives-intact" data-legacy-anchor></div>

## Vérifier l’arrivée

Un nouveau fichier est écrit sous un nom temporaire avant publication. Les copies simples qui ont la même taille que la source actuelle sont ignorées sans comparaison de contenu. Une copie vide est ignorée uniquement si la taille prévue était également nulle. Si une copie doit être écrite et que la taille de sa source a changé depuis le scan, relancez `aede scan` avant de réessayer. Une conversion existante non vide l’est aussi. Taille/existence servent à reprendre, pas à prouver l’identité.

Chaque sortie utilise un dossier temporaire privé créé exclusivement. Les anciens noms temporaires et liens symboliques de destination ne peuvent pas détourner l’écriture. Sans `--replace`, une copie simple de taille différente ou une conversion vide est conservée et signalée. La publication atomique refuse aussi un fichier créé entre-temps par un autre écrivain ; elle exige les liens physiques du système de fichiers, vérifiés avant les transferts concernés. FAT/exFAT et certains partages NAS ne les proposent pas : un `--replace` explicite permet alors la publication, mais autorise aussi le remplacement des fichiers existants. Une reprise qui ignore tous les fichiers déjà présents n’exige pas cette capacité. Ces contrôles ne protègent pas contre un processus qui remplace simultanément les dossiers parents.

`--verify` relit les copies simples **nouvellement écrites** et compare leurs octets à ceux de la source avec une mémoire bornée après vidange applicable. Les fichiers ignorés ne sont pas relus. `--replace --verify` les réécrit et vérifie volontairement.

Après une comparaison d’octets, Aède vérifie aussi que les fichiers relus correspondent toujours à leur état à l’ouverture. Toute modification détectée pendant la comparaison est signalée comme une erreur.

Si une source prévue non vide est passée à zéro octet, Aède demande un nouveau scan, même si `--verify-existing` trouve une destination vide.

Aède reprend une lecture interrompue par le système, y compris lors de la vérification de fin de fichier.

La comparaison des octets exige deux fichiers ordinaires et les contrôle avant de comparer leurs tailles. Un dossier est signalé comme une entrée invalide.

Un fichier prévu à zéro octet doit encore être vide au moment de la copie. Si un fichier annexe grandit après la planification, cette sortie est refusée et la copie déjà présente est conservée.

L’espace estimé compte seulement les écritures restantes et les encodages temporaires nécessaires à `--verify-existing`. Pour une conversion avec perte dont la durée est inconnue ou arrondie à zéro, l’estimation utilise la taille du fichier source. Une erreur de lecture des fichiers annexes demandés bloque le transfert ; un dossier illisible n’est pas considéré comme vide.

Pour une conversion WAV hors DSD sans durée connue, Aède estime celle-ci à partir de la taille et du débit de la source, puis utilise la fréquence d’échantillonnage, le nombre de canaux et la taille d’un échantillon PCM en sortie. L’estimation est au moins égale au double de la taille de la source encodée.

Pour une conversion DSD vers WAV ou FLAC, si la durée manque, Aède estime la taille des données PCM à au moins deux fois celle du fichier source, en tenant compte de la conversion du DSD64 brut à la fréquence PCM choisie. Si la durée est connue et que le nombre de canaux manque, l’estimation compte six canaux.

Les sondes et la vérification de chaque fichier refusent un dossier de destination qui a disparu. Les sous-dossiers sont créés un par un sous la destination existante, puis chaque fichier temporaire est créé dans un dossier parent existant. Lorsque le système indique l’espace disponible, le contrôle préalable lit la capacité du système de fichiers de destination, y compris pour un partage monté dont le nom contient des espaces.

La sonde de compatibilité des noms utilise un dossier de destination existant. Si le volume disparaît, le chemin reste absent et la copie signale que la destination est indisponible.

Si des chiffres dans le nom du partage ou du point de montage rendent ce relevé ambigu, l’espace disponible reste indéterminé. Le système de fichiers applique sa limite réelle pendant la copie.

Les estimations de conversion sont plafonnées uniquement après le calcul du nombre final d’octets.

La conversion d’une piste d’image utilise des fichiers temporaires privés. La vérification d’une conversion existante et son remplacement avec `--replace` fonctionnent sur une destination sans liens physiques.

Pour une piste copiée sans conversion, la vérification compare les octets encodés directement avec ceux de l’image. `--verify-existing` vérifie la copie déjà présente sans écrire d’export temporaire.

À la reprise d’une copie depuis une image de données ou un SACD, Aède vérifie que la piste sélectionnée existe encore dans l’image source. Relancez le scan si l’image a changé.

Avant de publier un export SACD ou de confirmer qu’une copie existante correspond, Aède revérifie l’image source après le contrôle ou la comparaison du fichier généré. La vérification d’un fichier converti depuis une image de données contrôle aussi la source après la comparaison. La conversion native de DSD vers PCM surveille le fichier source pendant le décodage. Sous Unix, ce contrôle tient compte de l’horodatage de changement de l’inode, même si la date de modification d’origine a été rétablie.

Les sources audio et annexes doivent être des fichiers locaux ordinaires ; une entrée périmée pointant vers un FIFO ou périphérique est refusée même en aperçu. L’encodage utilise un chemin local canonique, sans interpréter le nom comme un protocole FFmpeg. Les appels directs de conversion publient aussi depuis un temporaire isolé et ne peuvent pas tronquer une source via une destination liée.

Le système peut répondre depuis son cache : cela ne prouve pas la conservation durable ni remplace une relecture indépendante ultérieure. C’est différent du [contrôle de conteneur](integrity.md).

<div id="what-aède-refuses-to-do" data-legacy-anchor></div>

## Refus

- Destination de base absente : un baladeur débranché ne doit pas devenir un dossier interne. Seuls les sous-dossiers d’une destination existante sont créés.
- Chevauchement avec une racine suivie, à l’intérieur, à égalité ou au-dessus, même via lien symbolique.
- Sélection vide ou sans piste audio située dans un dossier suivi, options contradictoires, format ou qualité invalide. La même vérification de la sélection s’applique à l’aperçu et à la création d’une playlist.
- Espace prévu supérieur à celui disponible ; les tailles converties restent estimées et le disque peut encore se remplir ensuite.

Les chemins enregistrés des racines et leurs emplacements actuellement résolus restent protégés. Déplacer un dossier suivi derrière un lien symbolique ne rend pas son contenu admissible comme destination de copie. Une racine indisponible conserve la protection de son chemin enregistré sans bloquer une destination externe distincte.

Le bilan compte écrit, déjà présent et échoué. Un échec renvoie une erreur mais conserve le travail terminé. Relancer reprend ; `--replace` recommence volontairement.

Le tableau des échecs affiche littéralement les chemins sources et les raisons, y compris les textes qui ressemblent aux styles ANSI de l’application. Désactiver les couleurs retire les styles d’Aède sans effacer des caractères d’un nom de fichier ou d’un message d’encodeur. Le statut d’échec, la reprise et la conservation des octets déjà présents sont inchangés.

<div id="transcoding-on-the-way-out" data-legacy-anchor></div>

## Convertir à la copie

```sh
aede copy /Volumes/Phone --compress opus --quality 128k
aede copy /Volumes/Phone --compress mp3 --quality V0 --query "loved"
```

Cibles : `mp3`, `opus`, `aac` dans M4A, `vorbis` dans Ogg, `flac`, `wav`. Qualités : MP3 `V0`–`V9`, Vorbis `q0`–`q10` ou débit `192k`, interprété par l’encodeur choisi. `flac`/`wav` sans perte refusent la qualité ; qualité sans `--compress` aussi.

Une conversion vers une cible sans perte exige une précision PCM connue ; sinon elle est refusée avant encodage plutôt que de réduire silencieusement les échantillons. La conversion explicite vers une cible avec perte reste possible.

La conversion WAV accepte le PCM entier jusqu’à 32 bits et le PCM flottant de 32 ou 64 bits. La planification refuse les précisions non prises en charge dès `--dry-run`. Une source déjà en WAV peut toujours être copiée à l’identique.

Les sources WavPack flottantes n’affichent pas de précision PCM entière ; leur conversion en FLAC/WAV est donc refusée. Ce refus s’applique aussi lorsque la représentation du premier bloc audio reste indéterminée après 64 en-têtes de blocs WavPack. La copie à l’identique ou le choix explicite d’une cible avec perte restent possibles.

Seules les sources identifiées sans perte sont encodées. Les sources avec perte sont copiées telles quelles, même dans un autre codec cible. MP3 vers Opus reste donc MP3 ; MP3 vers FLAC n’invente pas une qualité sans perte.

Si des métadonnées anciennes indiquent le codec FLAC sans préciser le conteneur, le nom `.flac` identifie une source FLAC native, y compris à l’intérieur d’une image disque. Un conteneur Ogg indiqué dans les métadonnées demande toujours une conversion vers le FLAC natif.

FFmpeg est requis à la conversion réelle, sauf pour l’export natif DSD vers WAV. Par défaut, une reprise ignore les sorties converties non vides et signale les sorties converties vides sans appeler l’encodeur. Les autres fichiers du plan peuvent encore être copiés. Une sortie convertie absente, `--replace` ou `--verify-existing` exige l’encodeur correspondant. La conversion utilise plusieurs traitements en parallèle par défaut, et la copie simple en utilise un seul. `--threads N` remplace ce choix. La prévision ne lance pas l’encodage.

Les diagnostics de l’encodeur sont lus entièrement, mais seule une fin de taille bornée est conservée : les erreurs répétées d’une source corrompue ne s’accumulent pas en mémoire. Un encodage en échec préserve tout fichier de destination préexistant.

Une conversion qui ne produit aucun fichier ou produit un fichier de zéro octet échoue avant la publication, même si FFmpeg signale un succès.

Avant la publication d’une conversion sans perte, Aède vérifie que le résultat utilise la même représentation PCM que la source, entière ou flottante. Une profondeur en bits identique ne suffit pas à établir que les échantillons sont préservés.

Les métadonnées traversent selon les limites du conteneur/FFmpeg, depuis le conteneur et la première piste audio (dont les commentaires Ogg-FLAC). Si une clé existe dans les deux, la valeur du conteneur est prioritaire. Images intégrées possibles dans les chemins MP3/AAC/FLAC choisis ; limitations WAV/Vorbis/Opus. WAV ne conserve pas tous les crédits/champs personnalisés. Les images annexes restent indépendamment sélectionnables.

La conversion audio conserve les pochettes intégrées dans les formats qui les acceptent. Les pistes vidéo ordinaires sont écartées.

Avec `--verify`, Aède contrôle la durée lisible du résultat encodé et la compare à la durée source si elle est connue. Un FLAC doit aussi contenir un bloc audio décodable, même si son en-tête indique une durée positive. Les sorties PCM/WAV et FLAC de moins d’une milliseconde passent par un décodage natif borné pour vérifier la présence d’échantillons. Un résultat arrondi à zéro ne peut pas valider une source de plus d’une milliseconde. Ces contrôles ne comparent pas tous les échantillons décodés.

Un résultat encodé peut dépasser la durée source de deux secondes au maximum. S’il est plus court que la source, l’écart toléré correspond à la moitié de la durée source, arrondie à la milliseconde supérieure et comprise entre 250 ms et deux secondes.

La limite supérieure s’applique aussi si la durée mesurée de la source est arrondie à 0 ms. La comparaison est omise si la durée source est inconnue.

La vérification d’un WAV PCM converti contrôle aussi les limites des blocs RIFF et l’alignement des trames PCM. Une dernière trame incomplète entraîne un refus même si la durée affichée correspond à la source.

<div id="a-final-note-on-data-philosophy" data-legacy-anchor></div>

### Originaux et dérivés

Les dérivés convertis peuvent recevoir les tags de l’encodeur ; jamais les originaux. Sauvegarder l’archive séparément.

Voir [copy](cli/copy.md) pour toutes les options, [backup](cli/backup.md) pour les données personnelles/catalogue sans audio.

## Reprise contrôlée et playlists

`--verify-existing` compare les copies déjà présentes avec leur source. Pour une conversion, un nouvel encodage temporaire est comparé au fichier existant : une version d’encodeur ou des métadonnées non déterministes peuvent changer les octets malgré un audio équivalent. Un écart conserve le fichier existant et signale une erreur ; `--replace` autorise explicitement sa réécriture. FFmpeg et de l’espace temporaire sont nécessaires pour comparer une conversion.

Avec `--verify` ou `--verify-existing`, Aède décode un nouveau FLAC natif jusqu’à la fin avant de le publier ou de le comparer. Un flux tronqué est ainsi détecté même si son en-tête indique encore la durée attendue.

La vérification compare les octets jusqu’à la taille attendue. Une lecture qui s’arrête trop tôt invalide la comparaison même si les octets lus sont identiques.

Si Aède détecte qu’un fichier source ordinaire a changé pendant sa copie ou son encodage, le résultat est refusé et la destination existante est conservée.

`--playlists` crée `aede-selection.m3u8` dans l’ordre de sélection et adapte les M3U/M3U8 UTF-8 copiés avec `--extras all`. Les chemins suivent les noms adaptés et les extensions converties ; les entrées hors sélection, y compris les URL, sont omises et comptées. Une playlist existante différente reste intacte sans `--replace`.

La génération ou l’adaptation d’une playlist refuse un chemin de destination contenant un caractère de contrôle autre qu’une tabulation littérale. Avec `--safe-names`, les caractères de contrôle dans les noms de destination deviennent des tirets bas. Dans les commentaires et les titres des playlists, les caractères de contrôle non pris en charge deviennent des espaces.

Les fins de ligne LF et CRLF sont acceptées. Un chemin contenant un retour chariot en dehors de la fin de ligne est compté parmi les entrées omises.

Pour les chemins Windows, la copie cherche d’abord la graphie exacte. Les chemins usuels de lecteurs et de partages réseau peuvent correspondre à leur forme verbatim lorsque les noms gardent la même graphie. La copie ignore la casse seulement si une seule source sélectionnée correspond. Les entrées ambiguës sont omises et comptées.

Les chemins sources équivalents sont comparés avant le raccourcissement portable. Un composant Unicode peut dépasser la limite de sortie de 255 octets et désigner la même source sous Windows. [Règles des chemins Windows](https://learn.microsoft.com/fr-fr/windows/win32/fileio/maximum-file-path-limitation)

Dans une playlist Windows, `..` reste dans les limites du lecteur ou du partage UNC. Les chemins verbatim explicites comme `\\?\C:\Music\..\track.flac` sont omis lorsqu’ils contiennent un composant `.` ou `..`. Une entrée comme `\track.flac` part de la racine du lecteur ou du partage de la playlist. Les entrées comme `C:track.flac`, qui dépendent d’un dossier courant, sont omises.

Une entrée portant le préfixe verbatim natif `\\?\` est aussi omise si elle contient une barre oblique `/`. Les chemins usuels de lecteurs et de partages gardent leur traitement habituel des séparateurs.

Chaque M3U/M3U8 compagnon doit être un fichier ordinaire UTF-8 de 16 Mio au maximum, comme pour la lecture en ligne de commande. Un fichier trop volumineux, illisible ou dont une modification est détectée pendant la lecture interrompt la préparation avant toute copie.

La comparaison d’une playlist générée ou adaptée avec la destination existante, et la vérification du texte nouvellement écrit, utilisent un tampon de taille fixe. Un gros fichier de destination sans rapport n’est pas chargé entièrement en mémoire. Seul un texte identique est sauté ; un écart préserve toujours la destination sans --replace.

Un chemin relatif commençant par un espace, `#` ou `file:` reçoit le préfixe explicite `./` pour que le lecteur conserve le nom exact au lieu de le tronquer ou de lire un commentaire. Les noms audio, listes sources, ordre et répétitions restent inchangés.

Les playlists générées ou adaptées sont publiées une fois les pistes sélectionnées copiées ou reconnues comme déjà présentes. Si le transfert d’une piste échoue, les playlists déjà en place sont conservées et les nouvelles attendent une reprise réussie.

La copie omet les URI `file:/` des playlists qui accompagnent les fichiers, quelle que soit la casse du préfixe. La forme `./file:/…` désigne un dossier natif nommé `file:` lorsque le système de fichiers l’autorise.

Un préfixe explicite `./` ou `../` désigne aussi un chemin local qui contient `://`, par exemple `./file://Archive/track.flac` avec un séparateur répété.

Les entrées connues comme relatives qui ressemblent à un chemin absolu Windows, par exemple un dossier natif `C:` produisant `C:/01.flac`, reçoivent aussi `./`. La génération des playlists d’albums/artistes et les listes accompagnant une copie suivent cette règle ; les vrais chemins absolus Windows, UNC et verbatim conservent leur orthographe. Régénérer les playlists existantes pour actualiser les anciennes entrées ambiguës.

Les écritures utilisent un dossier temporaire privé créé exclusivement. Les liens symboliques dans les fichiers ou sous-dossiers de destination sont refusés. `--dry-run` ne crée aucune sonde ; sans politique explicite, les noms prévus sont conservateurs. Donner `--safe-names` ou `--raw-names` fixe la politique pour la prévision et le transfert. La conversion WAV conserve la précision entière ou flottante connue de la source ; une précision inconnue ou non prise en charge est refusée. La conversion des sources flottantes en FLAC est refusée, même en prévision : ce format entier quantifierait leurs échantillons. Un fichier déjà au format audio cible reste inchangé même si son extension est un alias. MP3 accepte V0–V9, Vorbis q0–q10, AAC/Opus uniquement un débit.

Les sources entières dépassant 24 bits exigent un encodeur FFmpeg prenant en charge le FLAC 32 bits ; un encodeur incapable est refusé. Les nouveaux fichiers sans perte sont contrôlés avant publication : précision, fréquence d’échantillonnage et nombre de canaux conservés, même sans `--verify`.

## Export des originaux vers une application desktop

Phémios peut récupérer les originaux sélectionnés depuis un Aède local ou distant puis réutiliser le moteur de copie/conversion pour un lecteur connecté à sa machine. La capacité `original_exports` de `/api/v1/status` annonce cette API : `POST /api/me/v1/exports/plan` accepte 1 à 200 références de pistes distinctes dans `references` et retourne les composants du chemin relatif portable, la taille et un jeton de version du fichier. La capacité supplémentaire `export_conversion_plans` accepte le champ facultatif `format` et fournit `output_components` / `output_key`, noms et clés des fichiers de destination après conversion selon les règles du moteur. Les originaux déjà compressés gardent leur format ; le client doit refuser les collisions entre sorties, y compris entre plusieurs lots. Les composants et jetons originaux restent ceux des fichiers à récupérer. `GET /api/me/v1/exports/original?ref=<référence>&stamp=<jeton>` transmet le fichier catalogué exact ; une source modifiée est refusée.

Ces opérations ne modifient ni le catalogue ni l’historique. Elles exigent une session utilisateur ou administrateur : accès anonyme, auditeur et contrôle parental actif sont refusés. Le transport revérifie la session et les règles pendant le transfert, y compris lorsque le destinataire cesse momentanément de lire. Aucune écriture vers un chemin fourni par le client n’est exposée sur le serveur. Il faut mettre à jour et redémarrer un ancien serveur Aède pour bénéficier de cette capacité ; la mise à jour de Phémios seule ne suffit pas.

L’aperçu valide la conversion selon les propriétés et le nom du fichier audio à transférer. Il refuse les conversions sans perte incompatibles et les exports SACD vers WAV qui dépassent la limite RIFF avant de télécharger les originaux.

L’aperçu vérifie aussi la taille et la date de modification cataloguées de chaque original. Si un original a changé ou est indisponible, il renvoie `409 export_unavailable`. Le téléchargement par GET n’accepte aucun corps de requête.

L’identifiant de révision inclut les métadonnées natives de changement du fichier. Il est comparé aux métadonnées du fichier ouvert au téléchargement. Un remplacement atomique peut ainsi nécessiter un nouvel aperçu même si la taille et la date de modification restent identiques. Pour les fichiers compagnons, l’aperçu vérifie la taille et la révision sans lire le premier bloc de contenu.

Les en-têtes `Range` ou `If-Range` répétés renvoient `400 invalid_query`. Une plage unique insatisfaisable renvoie `416`.

Les titres décochés sont exclus des copies de l’utilisateur local et des nouveaux M3U. Les listes M3U copiées avec les fichiers sont adaptées aux seuls titres retenus, même sans demander de liste supplémentaire. Une sélection entièrement décochée est refusée avant toute écriture. La copie ne supprime pas de fichiers déjà présents sur le périphérique.

Les annotations exactes dupliquées suivent la même priorité que la [génération des playlists](cli/playlist.md) : la première du propriétaire fait foi, sans fusionner ni supprimer les autres preuves.

Pour Phémios, la capacité `export_track_visibility` permet de demander `omit_hidden: true` au plan d’export. Aède renvoie les éléments retenus et les références ignorées ; Phémios vérifie que chaque référence demandée est comptabilisée. Chaque téléchargement utilise aussi `omit_hidden=true` : un titre décoché après l’aperçu provoque un refus et demande de recréer cet aperçu. Le contrat historique de récupération explicite d’un original reste disponible sans cette option.

Avec `omit_hidden=true`, la requête d’original revérifie la sélection du propriétaire après la préparation de la source, juste avant le lancement du lecteur de réponse. Décocher un titre pendant cette préparation refuse donc cet original. Ce contrôle précède le lecteur bloquant et ses files bornées ; modifier les exclusions n’ajoute pas de nouvelle règle d’interruption d’un transfert déjà accepté. Les contrôles de session et de politique parentale conservent leur comportement pendant le transfert.
