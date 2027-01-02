
<div id="formats-and-optional-tools" data-legacy-anchor></div>

# Formats et outils facultatifs

Aède distingue la lecture des tags/conteneurs du décodage audio pour écouter ou analyser. Un format catalogué n’est pas automatiquement un format de lecture native. Les fichiers originaux et leurs tags restent en lecture seule.

<div id="supported-formats-reading-the-library" data-legacy-anchor></div>

## Formats pris en charge : lire la bibliothèque

Les lecteurs principaux prennent en charge :

| Conteneur | Codecs | Tags | Origine de la durée |
| --- | --- | --- | --- |
| FLAC | FLAC | Vorbis Comment, ID3v2 initial | STREAMINFO |
| MP3 | MPEG 1/2/2.5 couches I–III | ID3v2.2/2.3/2.4, ID3v1 | Xing / VBRI / débit constant |
| MP4 | ALAC, AAC, AC-3, E-AC-3 | Atomes iTunes, champs libres `----` | `mvhd` |
| Ogg | Vorbis, Opus, FLAC | Vorbis Comment, indication de pochette FLAC | STREAMINFO FLAC ou chronologie des granules selon le codec |
| DSF / DFF | DSD brut, DST dans DFF | ID3 borné | Bits source ou nombre de trames DST |
| ISO SACD | DSD brut ou DST | Texte déclaré du disque et des pistes | Table des durées |
| Dossier Blu-ray | LPCM | Aucun ; le dossier nomme l’album | Chapitres de la playlist |
| WAV | PCM | `LIST/INFO`, bloc `id3 ` | `fmt ` + `data` |
| AIFF / AIFC | PCM | `NAME`/`AUTH`, bloc `ID3 ` | `COMM` |
| Matroska / WebM | FLAC, ALAC, AAC, PCM, Vorbis, Opus, MPEG audio, AC-3 et E-AC-3 avec `experimental-ac3` | Titre du segment, tags Matroska | Horloge source / durée du conteneur |

Extensions : `.flac`, `.mp3`, `.m4a`, `.m4b`, `.mp4`, `.alac`, `.ogg`, `.oga`, `.opus`, `.wav`, `.wave`, `.aif`, `.aiff`, `.aifc`, `.mka`, `.mkv`, `.webm`, `.weba`, `.dsf`, `.dff`, `.iso`. Les versions compilées avec `experimental-ac3` scannent aussi les fichiers `.m4v`. Un dossier `BDMV` est lu à partir de ses playlists ; voir [les dossiers Blu-ray](cli/scan.md#blu-ray-folders).

Les autres formats reconnus passent par `lofty` lorsqu’aucun lecteur principal ne correspond :

| Conteneur | Codecs | Tags | Origine de la durée |
| --- | --- | --- | --- |
| AAC | AAC | ID3v2, ID3v1 | En-têtes ADTS |
| WavPack | WavPack | APEv2, ID3v1 | En-têtes de blocs |
| Monkey’s Audio | APE | APEv2, ID3v1 | Descripteur |
| Musepack | Musepack SV7/SV8 | APEv2, ID3v1 | En-tête du flux |

Extensions : `.aac`, `.ape`, `.wv`, `.mpc`, `.mp+`, `.mpp`.

Le caractère sans perte d’un WavPack suit les propriétés déclarées du flux sélectionné, y compris les flux hybrides avec perte. Ces derniers n’affichent pas de profondeur PCM sans perte ; le lecteur partagé accepte aussi une paire `.wv`/`.wvc` sélectionnée explicitement. L’ouverture d’une source unique dans le catalogue ne découvre pas automatiquement les fichiers de correction. Pour les formats secondaires, le tag principal (par exemple APEv2 dans WavPack) précède les variantes historiques comme ID3v1, dont les valeurs distinctes restent disponibles. Relire les métadonnées avec `scan --full` applique ces règles aux entrées déjà en cache.

Un WavPack flottant conserve son codec connu et son caractère sans perte, mais sa précision PCM reste inconnue car les propriétés partagées ne décrivent pas cette représentation. Le contrôle de représentation PCM examine au plus 64 en-têtes de blocs WavPack pour identifier le premier bloc audio ; une représentation non résolue laisse aussi la précision inconnue. La conversion en FLAC/WAV est alors refusée avant encodage. La copie à l’identique et une conversion explicite avec perte restent possibles ; cela n’ajoute pas la conversion des WavPack flottants.

<div id="parser-precision-and-resilience" data-legacy-anchor></div>

### Précision et robustesse des lecteurs

Les lecteurs dédiés gardent les détails utiles aux étapes suivantes : délai/remplissage LAME, pré-suppression Opus, disposition des canaux et informations de flux ALAC. Les fichiers de régression couvrent entrées tronquées/mal formées et fichiers réels produits par des outils audio. Un tag lu ne vérifie pas tous les échantillons ni l’intégrité : voir [contrôles d’intégrité](integrity.md) et [analyses acoustiques attribuées](imported-analyses.md).

Pour l’audio MPEG, le codec annoncé suit la couche lue dans le flux (`mp1`, `mp2` ou `mp3`), au lieu de supposer la couche III à partir du nom `.mp3`. Cela n’ajoute aucune extension et ne garantit pas un nouveau décodeur de lecture.

Le lecteur de métadonnées MP4 traite les descriptions audio de versions 0 et 1. Les extensions QuickTime emploient d’autres champs : les versions plus récentes conservent des canaux/fréquences/précisions inconnus plutôt que d’interpréter leurs constantes de compatibilité comme des faits audio ; voir [la structure de version 2 documentée par Apple](https://developer.apple.com/documentation/quicktime-file-format/sound_sample_description_version_2). Les profils du décodeur de lecture restent distincts.

Les boîtes MP4 internes, ordinaires ou libres, doivent tenir entièrement dans les limites de leur parent. Les valeurs complètes déjà lues restent disponibles ; un contenu interne refusé n’empêche pas de lire les entrées suivantes dont les limites sont connues. Les petites boîtes inconnues restent ignorables. Un champ positionnel de label inutilisable garde un emplacement vide, pour conserver l’alignement de son identifiant. La présence d’une pochette exige des données complètes et non vides ; une entrée vide ou tronquée ne compte plus comme une image. Cet indice de présence reste distinct du décodage de l’image. Utiliser `scan --full` pour actualiser les anciens caches de métadonnées ; les fichiers originaux restent intacts.

Les valeurs scalaires MP4 de types 21 (signées) et 22 (non signées) partagent un décodage big-endian sur les 1 à 4 octets déclarés, y compris dans les champs libres. Le signe est conservé ; un entier vide ou trop long ne fournit pas de valeur numérique, au lieu de devenir zéro ou un préfixe tronqué. Les champs positionnels de labels et d’identifiants gardent un emplacement vide si la valeur est inutilisable. Les autres textes, images et structures piste/disque gardent leurs règles existantes. Utiliser `scan --full` pour actualiser les anciens caches de métadonnées sans modifier les fichiers sources.

Le texte MP4 de type 2 est décodé en UTF-16BE, conformément aux [types définis par Apple](https://developer.apple.com/documentation/quicktime-file-format/well-known_types). Champs ordinaires et libres partagent ce décodage, qui conserve noms Unicode, dates, crédits et paroles. UTF-8 et images gardent leur traitement existant. Les surrogates invalides deviennent des caractères de remplacement et une unité finale incomplète est ignorée. Utiliser `scan --full` pour actualiser les métadonnées déjà en cache ; audio et tags originaux restent intacts.

Le scan incrémental actualise les anciennes métadonnées des fichiers ordinaires et des morceaux à l’intérieur des images. La révision requise est le maximum de celles de leurs lecteurs. Les preuves d’intégrité des octets inchangés sont conservées ; une empreinte retenue exige des durées de programme inchangées, y compris pour chaque membre d’image.

Matroska et WebM utilisent le titre du segment si aucun tag `TITLE` exploitable n’est disponible, comme dans l’éditeur de tags. Un scan incrémental actualise automatiquement les anciennes métadonnées Matroska.

Les métadonnées Xing, VBRI et LAME doivent tenir dans la première trame MPEG : une trame suivante ne peut pas compléter un compteur de durée ou un champ gapless. Un en-tête complet reste lisible si l’audio suivant est tronqué ; les contrôles d’intégrité restent distincts. Les entrées MPEG déjà cataloguées actualisent ces faits dérivés une fois au prochain scan incrémental. Les preuves d’intégrité des octets inchangés sont conservées ; une durée de programme corrigée invalide son ancienne empreinte partielle.

Pour un MP3 à débit constant, un en-tête `Info` dont le compteur de trames est absent ou nul laisse la durée être estimée à partir de la taille des données si la première trame est complète. Un compteur exploitable reste prioritaire. Utilisez `scan --full` pour actualiser les métadonnées déjà en cache. [Implémentation de l’en-tête `Info` dans LAME](https://android.googlesource.com/platform/external/lame/%2B/refs/heads/jumper-stable-alt/libmp3lame/VbrTag.c)

Les en-têtes Xing, Info, VBRI et leurs extensions gapless sont lus uniquement en couche III. Les couches I et II gardent leur propre débit et leur durée estimée à partir de la taille, même si leurs données contiennent les mêmes marqueurs. Utiliser `scan --full` pour actualiser les entrées en cache. [Lecteur audio MPEG de FFmpeg](https://www.ffmpeg.org/doxygen/trunk/mp3dec_8c_source.html)

La désynchronisation ID3v2.3 est annulée sur le tag entier ; en ID3v2.4, elle l’est sur chaque trame après consommation de sa taille encodée, pour conserver la frontière des trames suivantes. L’identité de groupe et l’éventuel indicateur de longueur sont retirés avant le décodage du texte. Les jours/mois ID3 historiques `TDAT`/`TDA` sont conservés dans `recordingdaymonth`, séparément des valeurs `date` contenant une année.

Le lecteur ID3v1 natif utilise Latin-1 lorsque les octets du texte ne forment pas un UTF-8 valide ; les tags UTF-8 existants et la priorité des valeurs ID3v2 sont préservés. Les commentaires et paroles non synchronisées séparent le descripteur du corps : un corps vide ou sans séparation valide ne devient pas le texte du descripteur. Le champ ID3v2.3 `TCON` conserve les parenthèses initiales littérales échappées par `((`, y compris après un genre numérique, conformément à la [spécification des trames ID3v2.3](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.3.0.html). Utiliser `scan --full` pour relire les tags déjà en cache.

Un genre entre parenthèses comme `(Live)` reste intact, y compris après un ancien code numérique de genre. [Valeurs de genre ID3v2.4](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.4.0-frames.html#tcon)

Quand ID3v2 ne fournit aucun commentaire, le lecteur natif utilise celui d’ID3v1 ou d’ID3v1.1. Le commentaire ID3v1.1 est plus court et l’octet réservé au numéro de piste reste séparé. Le catalogue peut reprendre ce numéro si ID3v2 ne fournit aucune position exploitable, notamment s’il indique seulement un total. `scan --full` récupère ces commentaires ou numéros de piste dans un catalogue existant. [Spécification ID3v1](https://id3.org/ID3v1)

Le propriétaire d’un UFID ID3 désigne le namespace de sa base, comme décrit par [ID3](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.4.0-frames.html) ; [Picard associe l’identifiant d’enregistrement MusicBrainz](https://picard-docs.musicbrainz.org/en/latest/appendices/tag_mapping.html) à `UFID:http://musicbrainz.org`. Aède conserve aussi sa compatibilité HTTPS, casse du protocole/hôte et barre oblique finale unique. Un autre propriétaire ne fournit pas cette identité simplement parce que son hôte, chemin ou paramètre contient « musicbrainz ». Cela vaut aussi pour UFI historique. `scan --full` actualise les tags en cache sans réécrire les tags ni l’audio originaux.

Les clés MusicBrainz des champs personnalisés ID3 et MP4 sont normalisées une seule fois. L’identifiant de la piste dans une édition reste distinct de celui de l’enregistrement et ne crée ni ne divise les identités canoniques des enregistrements. Le champ de compatibilité `Track.mbid` continue de désigner l’enregistrement. Utiliser `scan --full` pour relire ces tags dans un cache de métadonnées existant.

Un identifiant d’artiste exige un seul nom crédité avant filtrage et un seul identifiant. Retirer un libellé de compilation comme Various Artists ne rend pas un champ d’artistes d’album multiples non ambigu et ne permet pas d’attribuer son identifiant au seul nom réel restant. L’affichage des compilations et l’admission des noms uniques conservent leurs règles. Un scan normal reconstruit ces identités du graphe depuis les tags conservés, sans réécrire les tags sources ni imposer une relecture complète des métadonnées.

Pour les anciens FLAC précédés d’un tag ID3v2, les commentaires Vorbis natifs sont prioritaires et les champs/valeurs ID3 distincts restent disponibles. Cette règle vaut pour la lecture par chemin comme par fichier déjà ouvert.

Les noms de labels et leurs identifiants MusicBrainz gardent leurs positions d’origine, y compris les valeurs vides et répétées, après normalisation des clés. Un nom non vide reçoit uniquement l’identifiant à sa propre position dans le même bloc de tags ; un nom vide ne crée aucun label. Les blocs natifs et secondaires gardent des paires indépendantes. Les autres champs textuels conservent leurs règles de nettoyage et de déduplication. La [liste des champs Vorbis Comment](https://www.xiph.org/vorbis/doc/v-comment.html) autorise les champs répétés ; l’appariement de ces deux listes est une règle du catalogue Aède. `scan --full` permet de relire les tags déjà en cache.

Les lecteurs de métadonnées, l’extraction des images intégrées et les vérificateurs natifs d’intégrité/résolution refusent les sources audio non ordinaires avant leur ouverture, notamment les FIFO déjà présentes ; les liens vers des fichiers ordinaires restent acceptés. Le descripteur ouvert est vérifié à nouveau, mais cette séquence métadonnées/ouverture n’empêche pas un remplacement concurrent du chemin.

Les propriétés MP4 proviennent des pistes audio, sans remplacement par une piste vidéo. Le WAV PCM extensible distingue les bits utiles de la largeur de stockage ; les codecs AIFC compressés non pris en charge n’ont pas de précision PCM ni de durée déduites.

Le débit WAV en kbit/s est calculé à partir du débit en octets déclaré, même si sa valeur en bits par seconde dépasse 32 bits. Utiliser `scan --full` pour actualiser une ancienne entrée du catalogue.

Un WAV qui contient plusieurs blocs `fmt ` ou `data` est signalé comme mal formé. Lorsque les deux blocs sont présents une seule fois, la durée se calcule à partir de la taille des données et du débit en octets, quel que soit leur ordre.

Dans un WAV extensible, tous les octets supplémentaires annoncés par `cbSize` doivent tenir dans le bloc `fmt `. L’octet d’alignement et le bloc suivant ne peuvent pas compléter l’extension. Utilisez `scan --full` pour revérifier les entrées en cache. [Référence WAVEFORMATEX de Microsoft](https://learn.microsoft.com/windows/win32/api/mmreg/ns-mmreg-waveformatex)

Une fréquence AIFF/AIFC qui ne peut pas être représentée par une fréquence positive du catalogue laisse la fréquence, la durée et le débit inconnus. Les autres tags lisibles, le nombre de canaux et la précision restent disponibles. Utiliser `scan --full` pour actualiser les métadonnées déjà en cache ; cette opération ne réécrit pas l’en-tête source.

Pour AAC dans MP4, les fréquences supérieures à 65535 Hz proviennent de la configuration du décodeur `esds`, lue avec des limites strictes, car elles ne tiennent pas dans le champ 16.16 de l’entrée audio. Les fréquences ordinaires conservent leur interprétation existante ; il ne s’agit pas d’un validateur complet des extensions HE-AAC ni d’un décodeur. Une configuration tronquée ou non prise en charge ne remplace pas la fréquence de l’entrée. Utiliser `scan --full` pour appliquer la fréquence corrigée aux métadonnées déjà en cache.

La recherche de durée Ogg suit les limites des pages complètes. Dans la fenêtre de fin, le CRC existant sert à reconnaître une page lors de la resynchronisation depuis une position inconnue ; cette lecture bornée n’est pas un contrôle d’intégrité du fichier entier et ne décode pas l’audio.

Les positions de granule négatives sont ignorées pour calculer la durée Ogg. Vorbis et Ogg FLAC utilisent leur propre chronologie, indépendamment du pre-skip d’Opus. Un paquet dont la continuation est rompue ou que la fin du fichier laisse incomplet ne fournit pas de tags. À la limite de lecture du scan, les champs complets d’un commentaire long peuvent encore être retenus. `scan --full` actualise les métadonnées Ogg et WAV déjà en cache.

La durée Opus vient de l’inspecteur partagé sans décodage, après retrait de l’origine des granules et du pre-skip. Elle suit le même flux logique que les tags, y compris dans un fichier multiplexé. Le [décalage d’origine du RFC 7845 §4.5](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.5) n’ajoute aucune durée audio. L’admission en lecture reste distincte. `scan --full` actualise les anciennes durées en cache.

Dans un fichier Ogg multiplexé, Aède choisit le premier flux audio pris en charge parmi les en-têtes initiaux. L’extraction de la pochette Ogg FLAC utilise le même flux. Le Vorbis multiplexé conserve ses métadonnées et laisse la durée inconnue quand l’inspecteur de flux unique ne peut pas l’établir. [Regroupement des flux Ogg](https://www.rfc-editor.org/rfc/rfc3533.html#section-4)

Ogg FLAC accepte un bloc de métadonnées complet avant les commentaires Vorbis. Il peut aussi indexer un flux qui contient un autre bloc de métadonnées sans commentaires. [Intégration de FLAC dans Ogg](https://www.rfc-editor.org/rfc/rfc9639.html#section-10.1)

<div id="dependencies-and-playback" data-legacy-anchor></div>

## Dépendances et lecture

La lecture AC-3 et E-AC-3 dans MP4 ou Matroska demande une compilation d’Aède avec `cargo build -p aede-cli --features experimental-ac3`. Les compilations standard lisent les métadonnées MP4 de ces codecs. Les [notes de qualification](../design/native-audio-qualification.md#ac-3-and-e-ac-3) décrivent les formats admis en lecture expérimentale.

`lofty` lit les formats secondaires. La bibliothèque Rust FlacCompagnon fournit l’analyse en processus. L’utilisateur n’installe pas l’exécutable FlacCompagnon séparé pour `aede analyze`.

Le lecteur progressif possède des chemins natifs testés pour FLAC, WAV PCM, MP3 LAME et Vorbis natif. AAC et ALAC essaient d’abord le lecteur natif partagé. La source candidate non publiée ajoute Opus mono/stéréo natif ; les profils Opus et AAC/ALAC hors de ses capacités conservent un décodage FFmpeg facultatif. Cela ne promet pas un chemin de lecture pour tous les autres formats catalogués. La [matrice globale des formats](../design/audio-format-matrix.md), en anglais, distingue les sources candidates locales, les profils natifs et les décodeurs de compatibilité des trois applications. [play](cli/play.md) détaille sélections et erreurs.

La lecture WAV native exige des positions de haut-parleurs explicites au-delà
de la stéréo et refuse les masques incohérents ou réservés. Le B-format
ambisonique exige un décodage spatial et est refusé par ce chemin de lecture.
L’identité flottante AIFF-C doit correspondre à la précision déclarée. Les
configurations AAC indexées 7, 11, 12 et 14 sont couvertes, avec l’ordre avant
large normalisé pour la configuration 7. Le PCM Matroska conserve sa véritable
représentation non signée, signée ou flottante.

Quand la détection native ignore un préfixe, les contrôles WAVE/AIFF/Matroska
utilisent la position réelle du conteneur sélectionné. Les canaux et la
chronologie AAC gardent ainsi la même interprétation que sans préfixe. L’ADTS
trouvé par ce lecteur utilise aussi le nombre exact d’échantillons codés. Cela
n’étend pas la reconnaissance du catalogue à tous les conteneurs préfixés et
n’admet pas les structures MP4 qui restent hors du profil pris en charge.

CPAL fournit une sortie native si compilation/système/périphérique le permettent ; sinon ffplay. Les archives Linux musl utilisent ffplay ; une compilation GNU Linux peut utiliser ALSA. FFmpeg intervient aussi dans `copy --compress` et certains chemins de spectrogramme/décodage. Les empreintes exigent `fpcalc` ou un FFmpeg contenant Chromaprint, non garanti dans une installation ordinaire.

<div id="why-preserve-decoder-details" data-legacy-anchor></div>

### Pourquoi garder les détails du décodage ?

Suppression du remplissage et bornes de trames soutiennent la continuité du traitement logiciel. Elles ne prouvent pas la continuité physique sur tous les périphériques. Jointures, vidange et performances NAS restent à valider. Le lecteur actuel ne doit pas être décrit comme universellement bit-perfect ou physiquement gapless.

Voir [installation](manual/install.md), [play](cli/play.md), [copy](cli/copy.md), [fingerprint](cli/fingerprint.md).

Le candidat source ajoute le FLAC 32 bits stéréo corrélé, les PCM entiers/flottants WAV et AIFF/AIFC, l’ALAC multicanal canonique, l’AAC-LC/HE-AAC v1/v2 et l’audio Matroska/WebM. DSF/DFF non compressé couvre DSD64/128/256/512, famille 44,1 kHz, avec un à six canaux nommés. Le DST64/128/256 dans DFF et les ISO SACD à secteurs logiques de 2 048 octets, en DSD brut ou DST, sont lus nativement. Le catalogue représente chaque ISO par son programme complet préféré ; l’API partagée permet aussi de sélectionner sa zone et sa piste sans extraction audio. Speex a été retiré. Le lecteur partagé accepte une paire WavPack `.wv`/`.wvc` explicitement sélectionnée ; le catalogue ne recherche pas automatiquement le compagnon. Voir les [preuves et limites](../design/native-audio-qualification.md). La reconstruction des applications et la validation matérielle restent distinctes.

Ogg FLAC conserve désormais les propriétés STREAMINFO, les commentaires et l’indication de pochette. Les références PCM 16/24/32 bits couvrent aussi la stéréo corrélée. Les limites de métadonnées, de publication des applications et de validation des périphériques restent distinctes du décodage natif.
