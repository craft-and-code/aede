# Fichiers audio compatibles

Ces capacités décrivent les sources Aède vérifiées, utilisées par la CLI native et Phémios. Les ajouts récents nécessitent une application et un moteur embarqué qui les incluent ; une modification des sources ne met pas à jour une application installée. Le navigateur et les lecteurs réseau conservent leur propre compatibilité.

## Décodage natif

Natif signifie décoder dans l’application, sans programme de décodage externe. Reconnaître une extension ne prouve pas que tous les profils du codec sont lisibles.

| Fichier ou codec | Caractéristiques prises en charge |
| --- | --- |
| FLAC | PCM entier jusqu’à 32 bits, y compris la stéréo32 corrélée ; contrôles CRC/MD5 sur les entiers originaux, distincts du DSP flottant. |
| Ogg FLAC | Métadonnées du catalogue, indication de pochette et lecture natives, y compris en PCM32. |
| WAV PCM | PCM entier et flottant IEEE 32/64 bits ; positions des haut-parleurs déclarées en multicanal. |
| AIFF / AIFC PCM | PCM entier, AIFC petit-boutiste pris en charge, flottant32/64 et déclarations multicanales vérifiées. Les autres compressions ne sont pas assimilées à du PCM. |
| ALAC dans M4A / MP4 | PCM16/20/24/32, mono/stéréo et dispositions Apple explicitement déclarées jusqu’à huit canaux. L’absence de positions multicanales nécessite l’option de compatibilité ci-dessous. |
| AAC dans M4A / MP4 | AAC-LC et HE-AAC v1/v2 dans les profils vérifiés ; conservation du retard, du remplissage et des fenêtres d’édition prises en charge. |
| AAC brut / ADTS | AAC-LC MPEG-2/4 vérifié, comptage des trames codées et tags ID3 de début/fin pris en charge. |
| Audio MPEG | Couches I, II et III, dont MP3 avec retrait du retard/remplissage déclaré par l’encodeur. |
| Ogg Vorbis / Opus | Vorbis natif ; Opus familles de mapping zéro/un jusqu’à huit canaux, avec pré-saut et fin vérifiés. |
| Monkey’s Audio / APE | Profils entiers historiques/récents, sources flottantes MACF et multicanales vérifiées, avec positions établies par la source. |
| WavPack | PCM entier/flottant jusqu’à huit canaux nommés, y compris lecture de la base hybride. Une paire de correction explicitement choisie est disponible dans l’API partagée ; le catalogue ne recherche pas automatiquement un `.wvc` voisin. |
| Musepack | SV7/SV8 mono/stéréo ; le lecteur de référence actuel exige un fichier de moins de 2 Gio. |
| DSF / DFF non compressé | DSD64/128/256/512 de la famille 44,1 kHz, un à six canaux nommés. L’écoute convertit en PCM filtré à 88,2 kHz par défaut, avec des profils explicites à 176,4/352,8 kHz ; l’analyse conserve un profil large bande distinct. |
| DST dans DFF | DST64/128/256 natif scalaire, avec contrôle CRC des bits originaux lorsqu’il est présent. |
| ISO SACD | DSD brut ou DST en secteurs de 2 048 octets ; pistes séparées dans le catalogue, lecture PCM/DoP sélectionnée et déplacements relatifs à la piste. |
| ISO de données / UDF | Fichiers audio ordinaires dans ISO 9660, Joliet, Rock Ridge ou UDF 1.02 ; pistes séparées, lecture PCM sélectionnée et exports des fichiers originaux. Chaque fichier conserve les limites de son codec. |
| Audio Matroska / WebM | Pistes FLAC, ALAC, AAC, PCM, Vorbis, Opus et MPEG prises en charge ; le codec sélectionné et sa chronologie déterminent la lecture possible. |

Positions ambiguës, audio corrompu/tronqué, configurations de codec non prises en charge et chronologies non vérifiées sont refusés. Les chaînes Vorbis séquentielles à fréquence/disposition constante sont prises en charge ; les autres chaînes Ogg restent hors du profil admis. Speex a été retiré. Cette liste n’ajoute ni WavPack DSD, ni WMA/ASF, TTA, Shorten ou codecs Dolby/DTS. Les images de données sont distinctes des SACD ; les révisions UDF plus récentes et les images optiques imbriquées restent hors du profil admis.

## Choisir la compatibilité ALAC

Par défaut, les positions doivent être déclarées au-delà de la stéréo. `aede play ... --assume-alac-layout` ou les Réglages de lecture de Phémios permettent de supposer l’ordre Apple standard si cette déclaration manque. Le choix concerne les prochaines ouvertures natives ; les déclarations malformées ou contradictoires restent refusées. Le fichier et ses métadonnées restent intacts.

## Précision du fichier, DSP et sortie physique

Décoder du FLAC32 ne signifie pas transmettre les entiers32 originaux au DAC : le traitement ordinaire utilise du PCM `f32`. Le [profil bit-perfect strict](../cli/play.md#playback-policies-and-strict-output) admet le FLAC/WAV mono/stéréo 16/24/32 bits originaux via sa route entière dédiée. DoP transporte séparément les mots DSD originaux, sans effets PCM, vers un périphérique compatible.

Le convertisseur partagé et la route source PCM native authentifiée acceptent 8–384 kHz ; la sortie périphérique native actuelle de Phémios accepte 8–192 kHz. Une fréquence ou précision source n’annonce pas le format effectivement négocié avec le périphérique. Une entrée multicanale connue peut être réduite en stéréo ; elle ne garantit pas une sortie DAC multicanale. Voir [les canaux](channels.md), [la fréquence](resampling.md) et [les diagnostics](output.md).

## Fichiers des images de données

L’image reste un seul fichier physique. Chaque fichier audio interne possède sa propre identité au catalogue et un nom interne, sans chemin système fictif. Métadonnées et lecture utilisent une copie temporaire privée du seul fichier audio choisi, sans extraire l’image complète. La copie de l’original lit directement ce fichier interne et conserve ses octets encodés et ses tags. À destination, ses sous-dossiers sont conservés sous `<image>.files/` ; la conversion suit les règles ordinaires de codec et d’encodeur. Voir [copy](../cli/copy.md) et le [contrat technique des images de données](../../design/data-images.md).

## Copies de pistes SACD et disques physiques

Chaque piste ISO sélectionnée s’exporte en DFF à bits DSD conservés, ou se convertit en PCM24 filtré à 88,2 kHz par défaut avec `--compress flac` ou `--compress wav`. WAV est natif, avec une limite RIFF de 4 Gio ; FLAC utilise l’encodeur FFmpeg existant. Les playlists de destination désignent les fichiers individuels. La conversion PCM ne préserve pas les bits DSD originaux. `--dsd-pcm-rate 176400` ou `352800` sélectionne une autre fréquence ; le filtre à 30 kHz est conservé. Voir [copy](../cli/copy.md).

Lire une ISO n’ajoute pas l’accès optique à la couche SACD dans Audio CD. La route CD-DA/CUE de Phémios reste stéréo PCM16 à 44,1 kHz ; la couche CD d’un disque hybride est distincte de sa couche SACD. La [matrice technique](../../design/audio-format-matrix.md) détaille profils et preuves.

Les chaînes Ogg/Vorbis séquentielles sont natives si la fréquence et la disposition des canaux restent identiques. Le catalogue additionne les durées ; chaque maillon conserve son propre rognage. Le lecteur valide les pages et refuse multiplexage, corruption et fins manquantes. L’ouverture parcourt les pages compressées, sans charger le programme en mémoire.
