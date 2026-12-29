# play — Écouter la musique

play accepte un fichier, un dossier parcouru récursivement dans l’ordre, un M3U/M3U8, une collection ou un nom catalogué. collection:NOM désigne explicitement une collection. Les chemins relatifs d’une playlist partent de son dossier, pas du terminal. Un M3U/M3U8 est limité à 16 Mio et doit être un fichier local ordinaire. Une modification détectée pendant la lecture du fichier interrompt la préparation et permet de relancer la commande. Les chemins audio doivent être en UTF-8 valide pour éviter toute collision de clés dans l’historique et le cache de volume. Fichiers/dossiers se lisent sans scan ; noms et collections demandent un catalogue.

Une sélection comme `AC/DC` peut désigner une entrée du catalogue. Pour un chemin relatif à plusieurs composantes, Aède cherche d’abord le fichier ou le dossier, puis exige une correspondance exacte du nom. Le préfixe `./` désigne explicitement un fichier ou un dossier relatif.

Lors de l’écoute d’une discographie cataloguée, Aède classe les albums du plus ancien au plus récent. Les albums sans année et les anciennes entrées dont l’année vaut zéro passent en dernier.

Dans les terminaux macOS/Linux et la console native Windows, les touches ci-dessous fonctionnent sans Entrée. Avec l’entrée standard redirigée, les commandes interactives sont désactivées et la sélection avance automatiquement avec les modes de répétition et de mélange demandés. Les écoutes sont enregistrées dans les données personnelles. La saisie console Windows est implémentée ; sa validation sur une console et un périphérique audio Windows réels reste à effectuer.

La lecture sans effets est le défaut : normalisation désactivée, graves et aigus neutres. Aède privilégie la fréquence source, mais peut effectuer les adaptations indispensables à la sortie ; ce mode pratique ne garantit pas le bit-perfect. Choisir `--playback=dsp` active la normalisation album automatique pour un album catalogué, ou track pour les autres sélections, vers -18 LUFS. Un réglage explicite de normalisation ou de tonalité non neutre choisit également DSP lorsqu’aucun mode n’est précisé. Les mesures actuelles FlacCompagnon, tags ou valeurs en cache peuvent fournir le gain ; une mesure manquante se calcule sans changer le niveau en cours de piste. Les hausses graves/aigus réservent une marge.

La sortie native ordinaire utilise CPAL lorsqu’il est disponible, sinon ffplay ; les profils Opus/AAC/ALAC qualifiés sont décodés nativement ; les formats hors de ces profils peuvent nécessiter le décodage de compatibilité FFmpeg. Les archives Linux statiques exigent ffplay et n’incluent pas la sortie ALSA directe stricte. Le niveau et le garde de sortie ordinaire signalent les dépassements d’échantillon ; cette route historique n’a pas de limiteur dynamique ; un profil partagé permet d’activer explicitement la protection true peak. La lecture stricte contourne les protections qui modifieraient le signal. La continuité matérielle et l’identité de la sortie numérique restent à mesurer.

AEDE_AUDIO_BACKEND choisit la sortie locale : absent, essayer native puis ffplay ; native exige la sortie native sans repli ; ffplay choisit explicitement ce programme. Toute autre valeur est refusée. Exemple macOS/Linux : `AEDE_AUDIO_BACKEND=ffplay aede play "/path/to/track.flac"`. Avec PowerShell, définir `$env:AEDE_AUDIO_BACKEND = "ffplay"` avant play. Cela choisit la sortie, pas le décodeur ni la qualité DSP. Un `--output-device` explicite doit être respecté et désactive le repli. La lecture stricte exige toujours une route native admissible nommée et refuse ffplay imposé.

`--dsp-profile FILE` charge le profil complet partagé Aède : préampli, graves/aigus, égaliseur paramétrique de 1 à 32 bandes, convolution à coefficients intégrés, crossfeed et protection true peak. Le profil sélectionne DSP et ne se combine pas avec `--normalize`, `--bass` ou `--treble`, une route originale DoP/bit-perfect ou `--list-devices`. Un document version 1 contient `version`, `processing`, `normalize`, `bass`, `treble`, `preamp` et les effets facultatifs ; les valeurs et ressources sont validées par le même code que les clients natifs. Les analyses restent faites sur la source originale. Voir le [contrat partagé](../../design/shared-audio.md). Les profils peuvent aussi conserver les preuves d’une correction acoustique guidée et les réglages de routage, gain/polarité, délai, EQ et IR mono des canaux source avant réduction en stéréo. La disposition des canaux doit correspondre exactement. Ces traitements sont refusés dans les modes de restitution des bits originaux. La capture microphone relève du service SDK/client natif explicite ; lancer la lecture CLI ne déclenche aucune mesure.

Les fichiers de profil et les imports de préréglages refusent les clés JSON répétées, y compris dans les réglages imbriqués.

La normalisation d’album préparée conserve un gain fixe. Chaque réutilisation vérifie l’identité source de tous les membres de l’album, y compris ceux déjà joués. Une source modifiée provoque un refus et demande un nouveau démarrage, plutôt que réutiliser une ancienne mesure ou changer le gain au milieu de l’album.

## Syntaxe et arguments

```text
aede play <file|folder|m3u|collection|artist|album|track> [--playback without-effects|bit-perfect|dsp] [--output-device ID] [--dsd-output pcm|dop] [--assume-alac-layout] [--ramp-ms N] [--seek TIME] [--repeat off|one|all] [--shuffle off|random|smart] [--seed U64] [--lyrics] [--dsp-profile FILE | --normalize off|track|album] [--bass DB] [--treble DB]
aede play --list-devices
```

Une sélection ; entourer de guillemets noms/chemins avec espaces. Préfixer une collection par collection:.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--playback without-effects\|bit-perfect\|dsp` | Choisir le mode de lecture local. Sans effets par défaut, sauf si des effets non neutres demandent explicitement DSP. Le mode bit-perfect strict exige un `--output-device` admissible. |
| `--output-device ID` | Choisir l’identifiant natif exact, préfixé par son backend, affiché par `--list-devices`. Un appareil absent ou incompatible produit une erreur ; aucun remplacement par défaut ni repli ffplay. |
| `--dsd-output pcm\|dop` | PCM par défaut. `dop` transporte les bits DSF/DFF DSD64/128 originaux vers un DAC DoP explicitement choisi par son identifiant CoreAudio, WASAPI ou ALSA matériel, sans conversion PCM ni repli. Demande without-effects ; effets et paroles refusés. |
| `--dsd-pcm-rate 88200\|176400\|352800` | Fréquence de conversion DSD native avant adaptation au périphérique ; 88,2 kHz par défaut. Filtre à 30 kHz conservé. Refusé avec DoP, bit-perfect et --list-devices. |
| `--ramp-ms N` | Régler les rampes des commandes PCM natives de 0 à 100 ms ; 5 ms par défaut. Zéro désactive le lissage. L’option explicite exige une sortie native et refuse le repli ffplay, DoP et le mode strict bit-perfect. Concerne démarrage/reprise/pause/arrêt, sans modifier les enchaînements naturels. |
| `--assume-alac-layout` | Supposer l’ordre Apple habituel pour un ALAC multicanal sans disposition chan (3–8 canaux). Désactivé par défaut, lecture seulement. Les dispositions déclarées invalides ou contradictoires restent refusées. Incompatible avec bit-perfect, DoP et --list-devices. |
| `--list-devices` | Afficher les noms et identifiants des sorties natives locales sans jouer d’audio. Utiliser seul, sans sélection ni options de lecture. |
| `--seek TIME` | Commencer la première occurrence lue à une position en secondes, `mm:ss` ou `hh:mm:ss`, avec jusqu’à trois décimales. Zéro par défaut. |
| `--repeat off\|one\|all` | Arrêter en fin de sélection, répéter le morceau ou répéter toute la sélection. off par défaut. |
| `--shuffle off\|random\|smart` | Garder l’ordre de sélection, mélanger uniformément ou privilégier des transitions progressives entre genres. off par défaut. Le mode smart demande un catalogue. |
| `--seed U64` | Reproduire un ordre mélangé avec une graine entière non signée sur 64 bits. Demande random ou smart. Sinon, une graine est générée et affichée. |
| `--lyrics` | Remplacer le spectre par les paroles locales synchronisées ou un aperçu de quatre lignes sans horodatage. Demande une sortie Terminal ; ne télécharge rien. |
| `--normalize off\|track\|album` | Choisir la normalisation. Off hors DSP ; en DSP, album par défaut pour un album catalogué, track sinon. Track/album explicite demande DSP si le mode est omis ; incompatible avec without-effects/bit-perfect explicite. |
| `--bass DB` | Réglage large des graves, de -12 à +12 dB. 0 est neutre ; les hausses réservent une marge. |
| `--treble DB` | Réglage large des aigus, de -12 à +12 dB. 0 est neutre ; les hausses réservent une marge. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

<div id="playback-policies-and-strict-output" data-legacy-anchor></div>

## Modes de lecture et sortie stricte

| Mode | Signal et incompatibilités |
| --- | --- |
| `without-effects` | Aucune correction de sonie ou de tonalité choisie. Privilégier la fréquence source ; conversion prise en charge, réduction des canaux et protection ordinaire peuvent rester nécessaires et sont signalées. |
| `bit-perfect` | Garder les échantillons entiers originaux, leur fréquence et l’ordre mono/stéréo. Aucun gain, EQ, rééchantillonnage, réduction de canaux, limiteur, écrêtage ni dither ; un élargissement exact du conteneur est permis. Toute source, route ou configuration incompatible est refusée. |
| `dsp` | Appliquer normalisation et tonalité choisies, avec adaptations de fréquence/canaux, marge et protection de sortie. |

Les options neutres (`--normalize=off --bass=0 --treble=0`) sont acceptées dans tous les modes. Sans `--playback`, `--normalize=track`, `--normalize=album` ou une valeur graves/aigus non nulle choisit DSP ; imposer le mode sans effets ou strict avec ces effets actifs produit une erreur. DSP explicite conserve la normalisation automatique existante, sauf remplacement par `--normalize=off`. Mode et appareil sont choisis pour cette commande ; aucune configuration persistante par appareil n’est ajoutée. PCM natif v1 et diffusion des originaux pilotée par le client gardent leurs contrats séparés.

Pour un FLAC à 96 kHz sur une sortie limitée à 48 kHz, le mode sans effets peut convertir et le signaler ; le mode strict refuse. Si représentations et route sont compatibles, sans effets peut conserver les échantillons, mais seul le mode strict impose le refus plutôt que l’adaptation.

La sortie entière native sans effets évite le dither pour les valeurs exactement représentables. Une conversion réduisant nécessairement la précision utilise encore le quantificateur existant et signale son nombre d’interventions ; voir [la sortie entière](../dsp/dither.md). La lecture stricte refuse ce compromis.

Le premier backend strict concerne Linux avec glibc et une sortie matérielle ALSA directe. Utiliser `aede play --list-devices`, puis copier un identifiant matériel tel que `alsa:hw:CARD=0,DEV=0` dans `--output-device`. La source doit être un FLAC natif ou un WAV PCM petit-boutiste, entier sur 16/24 bits, mono/stéréo. La route ouverte doit établir fréquence originale, précision effective suffisante, association des canaux et neutralité des contrôles pris en charge ; routes à plugins/mélangeur et faits inconnus sont refusés. macOS, Windows et binaires musl statiques refusent actuellement le mode strict, faute de backend direct admissible. Compiler la sortie native sous Linux glibc demande les en-têtes ALSA de développement et pkg-config.

Le matériel ALSA sélectionné doit exposer un contrôle lisible de la carte des canaux de lecture, cohérent avec le PCM ouvert. Une carte des canaux absente est refusée même pour un appareil stéréo ; une association configurée dans ALSA ne suffit pas à établir l’ordre matériel.

L’implémentation ALSA directe possède des tests de simulation logicielle et de signatures d’API. Compilation native Linux, édition des liens et fonctionnement réel de ce backend restent non vérifiés ; une configuration Linux simulée sur un autre système ne les valide pas. La capture numérique sur l’appareil visé constitue une étape d’acceptation supplémentaire et distincte.

Les erreurs strictes, interruptions de flux et changements de route arrêtent la préservation, sans activer silencieusement une conversion ou une reprise. Le mode est implémenté et contrôlé par des tests logiciels ; cela ne certifie pas tous les DAC : les captures numériques pour chaque matériel, pilote et réglage restent à effectuer. Aède ne change pas le volume système pour rendre la route admissible. Choisir un volume d’écoute adapté sur le DAC ou l’amplificateur avant la lecture ; conserver les échantillons ou limiter les true peaks ne garantit pas la protection du matériel.

La pause stricte exige une pause matérielle sans abandon de trames du programme. Si l’appareil ne le permet pas, Pause met fin au flux strict avec une erreur, au lieu d’ajouter un fondu, de redémarrer ou de sauter de l’audio.

Un MD5 audio FLAC présent est vérifié pendant le décodage dans les trois modes, indépendamment de la sortie. Son verdict devient définitif uniquement à la fin complète de la source, avant une fin normale réussie. Une somme absente reste inconnue ; ce contrôle ne compare pas continuellement le signal au DAC. Voir [l’intégrité pendant la lecture](../integrity.md#flac-audio-md5-during-playback).

Pour valider une route, suivre le [protocole technique d’acceptation stricte](../../coding/bit-perfect-acceptance.md), en conservant séparément les preuves de source, plateforme native et capture numérique. Le [guide de sortie](../dsp/output.md#bit-perfect-acceptance-evidence) résume ce qu’établit chaque contrôle. Une comparaison synthétique ou un retour logiciel n’est pas un verdict sur un DAC matériel.

## DSD sans conversion PCM

Le candidat non publié ajoute `--dsd-output=dop` avec un DAC connu compatible : `coreaudio:<UID>` sur macOS, `wasapi:<identifiant-endpoint>` sur Windows ou `alsa:hw:<carte>,<périphérique>` sur Linux. `aede play --list-devices` affiche les identifiants sans démarrer de son ; cette liste ne certifie pas leur compatibilité. Exemple :

```sh
aede play "/path/to/track.dsf" --dsd-output=dop --output-device="coreaudio:COMPATIBLE-DAC-UID"
```

DSF/DFF non compressé, DSD64/128, mono/stéréo. Le mono est copié à l’identique vers les deux canaux du DAC. La porteuse est à 176,4/352,8 kHz ; les bits restent du DSD. CoreAudio exige une route entière non mixable ; WASAPI demande une sortie RAW exclusive ; ALSA ouvre le sous-flux matériel précis. Tous exigent une association stéréo, 24 bits valides, la fréquence de porteuse exacte et des contrôles neutres. Un DAC, format ou fichier incompatible produit une erreur, sans repli PCM/ffplay. `AEDE_AUDIO_BACKEND` doit être absent ou `native`. Choisir le niveau d’écoute sur le DAC/amplificateur.

Linux GNU active DoP ALSA par défaut. Le binaire musl statique demande une compilation avec `dop-alsa` et une libasound cible. L’exécution native Windows/Linux et les essais sur DAC restent à qualifier ; les vérifications croisées locales contrôlent uniquement les sources.

Pause, déplacements, ordre et historique sont disponibles ; le spectre PCM et `--lyrics` ne le sont pas. Les changements de piste/déplacements recréent la route et ne promettent pas une lecture sans coupure. Un déplacement relatif part de la position exacte et s’aligne sur un mot DoP. Un déplacement jusqu’à la fin s’arrête à la fin de la source, même si le dernier mot est partiel. L’historique compte les bits transmis à la sortie native, pas une confirmation physique du DAC. Une visite de moins d’une milliseconde n’ajoute ni événement d’écoute ni compteur et ne réécrit pas les données personnelles. Les Apps existantes et le transport PCM de Phémios restent inchangés. La reconnaissance DoP, la restauration et l’identité physique des bits doivent encore être qualifiées sur le matériel. Voir le [contrat technique DoP](../../design/dop-output.md).

## Exemples

```sh
aede play "$HOME/Music/album/01.flac"
aede play --list-devices
aede play "$HOME/Music/album/01.flac" --playback bit-perfect --output-device alsa:hw:CARD=0,DEV=0
aede play "Kind of Blue" --playback dsp
aede play "Kind of Blue" --normalize album
aede play collection:Road --bass 2 --treble -1
aede play "$HOME/Music/album/album.m3u" --normalize off
aede play "Kind of Blue" --seek 02:15.500
aede play collection:Road --shuffle random --repeat all
aede play collection:Journey --shuffle smart --seed 42
aede play "Kind of Blue" --lyrics
```

<div id="terminal-controls" data-legacy-anchor></div>

## Commandes du Terminal

Garder le terminal actif ; ces touches commandent directement Aède, sans Entrée. Windows Terminal et la console classique utilisent les événements clavier natifs ; PowerShell ISE et les autres hôtes sans entrée console ne fournissent pas ces commandes. Les lettres sont reconnues en minuscules et majuscules. Les relâchements de touche et les événements souris/fenêtre sans rapport ne déclenchent aucune action de lecture.

| Touche | Action |
| --- | --- |
| Espace | Pause/reprise. |
| `n` ou Droite | Occurrence suivante, même avec la répétition du morceau. |
| `p` ou Gauche | Occurrence précédente, ou recommencer le morceau après trois secondes. |
| `[` / `]` | Reculer/avancer de dix secondes dans le morceau. |
| `r` | Faire défiler la répétition : off → one → all → off. |
| `z` | Faire défiler le mélange : off → random → smart → off. Sans catalogue, smart est sauté avec une explication. |
| `q`, `s` ou Ctrl-C | Arrêter, sauvegarder l’historique et revenir au shell. |

Pendant la lecture interactive, la saisie n’est pas affichée. Aède restaure le mode d’entrée initial après un arrêt normal ou une erreur. Ctrl-C suit le même arrêt ordonné avec sauvegarde d’historique que `q` ; il annule aussi une séquence d’échappement de touche incomplète avant de demander l’arrêt. Sous Windows, il est lu comme une touche console plutôt que terminer immédiatement le processus. Une erreur de lecture de l’entrée ou de restauration du mode est signalée.

Sous Windows, les crochets saisis avec AltGr sur un clavier français sont reconnus. La sélection à la souris de la console classique est désactivée pendant la lecture pour éviter qu’elle bloque les entrées/sorties et interrompe l’audio ; le réglage initial est rétabli à la sortie.

Sous Windows, la pause nécessite la sortie native. Avec ffplay, la touche Pause signale que cette commande est indisponible et la lecture continue.

Répétition et mélange se changent aussi pendant une pause. Un changement de mélange conserve l’occurrence actuelle et celles déjà passées ; seules les occurrences restantes sont réordonnées. Désactiver le mélange restaure leur ordre relatif initial. Cela ne coupe pas le morceau en cours. Précédent suit l’ordre réellement joué, y compris le cycle précédent de répétition complète lorsqu’il est encore conservé.

Après un changement de piste ou un déplacement pendant une pause avec ffplay, la reprise démarre la lecture avec le nouveau processus. Sur la sortie native, Suivant, Précédent et les déplacements ciblent le dernier morceau entendu jusqu’à la consommation de la première trame du morceau suivant.

Pendant une pause, Aède vérifie la sortie native et ffplay entre deux attentes clavier. Si ffplay est déjà arrêté alors que son entrée PCM est encore ouverte, Aède signale une erreur de sortie, y compris au moment de vider le tampon de fin de piste.

## Se déplacer dans un morceau

`--seek` s’applique à la première occurrence effectivement jouée, y compris la première d’un ordre mélangé. Les morceaux suivants et les répétitions commencent à zéro. Reculer avant le début ramène à zéro ; avancer au-delà de la fin termine l’occurrence et suit le mode de répétition actif. Le déplacement conserve la pause.

Le décodeur rouvre la source puis décode progressivement le début pour l’écarter, avec une mémoire de travail bornée. Cette partie sautée ne passe ni dans le DSP, ni dans la sortie, ni dans l’historique. La position est arrondie vers le bas à une trame source ; son affichage utilise les millisecondes. Le déplacement n’est pas instantané par index : son coût augmente avec la position visée, et une lecture lente du fichier ou du décodeur peut retarder une commande entre deux contrôles d’annulation. Le déplacement réinitialise l’audio en attente et l’état DSP.

Plusieurs déplacements pendant une même visite créent une seule écoute incomplète, excluant pauses et parties sautées. Les segments inférieurs à une milliseconde sont cumulés avant l’arrondi final. Une visite partielle ne publie jamais une mesure de loudness du morceau entier. Sur la sortie native, en mode ordinaire comme en mode strict, l’historique compte les trames consommées pour chaque morceau. Une écoute complète exige la fin normale de la source et la consommation de ses trames. Avec ffplay, la durée d’une écoute interrompue est estimée à partir des trames soumises et du temps actif. L’estimation s’arrête à la dernière trame soumise et reprend à l’arrivée d’une nouvelle trame complète. Le transport natif distant compte séparément les trames confirmées par le client. Vérifier la lecture physique au DAC demande une mesure distincte.

Si la sortie refuse la reprise, l’historique local ordinaire conserve la limite atteinte avant la pause. Le temps passé en pause ne devient jamais du temps d’écoute.

Aède surveille la sortie pendant l’attente d’espace pour envoyer du PCM ou préparer d’autres occurrences, ainsi que pendant la vidange du périphérique. Si la sortie native ne consomme plus de trames pendant cinq secondes de lecture active, Aède signale une erreur et conserve l’historique correspondant aux trames consommées.

Une fois la durée confirmée par le décodage, elle borne la position affichée et le point de départ d’un déplacement, même quand la dernière trame rééchantillonnée est arrondie au-dessus de la fin de la source.

Si la lecture et l’enregistrement de l’historique échouent tous deux, la CLI signale les deux erreurs.

## Répétition

`off` joue chaque occurrence une fois puis s’arrête. `one` recommence l’occurrence actuelle à sa fin naturelle. `all` entame un nouveau cycle complet après la dernière occurrence. Suivant contourne la répétition du morceau ; après la dernière occurrence, il arrête avec off ou one et commence le cycle suivant avec all. Arrêt termine toujours la session. En lecture PCM, `all` passe les pistes vides et s’arrête avec une erreur si toute la sélection est vide. En mode `one`, une piste vide provoque un arrêt avec une erreur.

Avec mélange et répétition complète, chaque cycle utilise une nouvelle graine dérivée de la précédente. Précédent peut revenir au cycle antérieur conservé ; avancer à nouveau réutilise le cycle suivant déjà préparé. File, modes et position ne sont pas persistés à la fermeture de la commande. Le worker d’historique séparé conserve au plus 64 événements en attente. Un stockage durablement lent freine la lecture au lieu de faire croître la mémoire indéfiniment. Cela peut retarder l’audio et les commandes jusqu’à la progression du stockage, particulièrement avec des morceaux répétés extrêmement courts.

## Les deux modes aléatoires

`random` est le mélange uniforme classique : une permutation de Fisher–Yates avec graine donne la même chance à chaque occurrence. Aucune restriction de genre ou d’artiste. Les doublons d’un M3U restent des occurrences distinctes, toutes jouées une fois par cycle.

`smart` privilégie de petits pas entre styles, puis varie les artistes et les albums parmi ces choix proches. Par exemple, une sélection contenant les enregistrements appropriés peut passer par classique → Third Stream → jazz → soul/funk → hip-hop → rap. Cela illustre des points de rencontre musicaux, pas une chronologie historique : la musique a plusieurs influences et l’année de sortie ne détermine pas son style. [Le NEC présente la rencontre classique/jazz du Third Stream](https://necmusic.edu/on-campus/library/archives-and-special-collections/archival-collections/gunther-schuller/) ; [la Library of Congress décrit plusieurs influences du hip-hop](https://www.loc.gov/collections/songs-of-america/articles-and-essays/musical-styles/popular-songs-of-the-day/hip-hop-rap/).

Le calcul utilise les genres et crédits du catalogue : aucune analyse audio, aucun BPM, service IA ou accès réseau. Les genres de chaque piste sont prioritaires ; l’union des genres d’une compilation ne rend pas tous ses morceaux similaires. Scanner d’abord et conserver des tags de piste utiles. Un fichier absent d’un catalogue existant reste dans la sélection avec des métadonnées inconnues. Sans genre utilisable, smart revient à un mélange uniforme et signale l’absence d’informations.

Ces modes pilotent `aede play`. Les clients Subsonic comme Submariner gèrent leurs propres commandes de répétition, déplacement et mélange ; leur bouton aléatoire habituel ne demande pas l’ordre intelligent d’Aède. PCM natif v1 accepte aussi des files ordonnées finies pour enchaîner les pistes compatibles. Son [extension interactive facultative](../server/playback.md#files-interactives-déplacement-et-reprise-persistante) ajoute déplacement, édition de la suite et reprise privée sauvegardée, avec des commandes client distinctes ; répétition et aléatoire natifs restent des choix du client. Les commandes CLI ne pilotent pas ce transport distant.

Toutes les occurrences sont conservées. Si un morceau intermédiaire manque, a déjà été joué ou est épuisé, smart joue quand même les styles restants et signale les ruptures prévues, puis nomme la rupture au début de la transition concernée. Il signale aussi les transitions qu’il ne peut pas évaluer faute de genres. Cette heuristique est bornée : une rupture signalée ne prouve pas l’absence d’un meilleur trajet global. Elle n’invente pas de morceaux intermédiaires et ne réduit pas la sélection à un seul genre.

## Expert — mélange intelligent version 2

### Métadonnées et graphe de genres

Chaque profil conserve au plus huit genres normalisés, huit artistes principaux/invités et quatre labels, ainsi que l’identité de la piste, celle de l’album et son année. Les liens de genres directement attachés à la piste sont prioritaires ; le repli sur l’album et ses cooccurrences excluent les compilations. La normalisation traite casse, accents et ponctuation, avec des alias prudents comme R&B/rhythm and blues, hiphop/hip-hop et classique/classical. Un genre composé peut rejoindre un genre de base sur des mots complets ; une simple sous-chaîne ne suffit pas.

Un socle d’affinités non orientées comprend 69 genres et 96 liens, de coût 90 à 280. Ces liens et coûts sont des choix de lecture, pas des similarités scientifiquement mesurées ni une généalogie. Le graphe ajoute les genres personnalisés fréquents de la sélection, jusqu’à 512 nœuds au total. Les métadonnées omises ou limitées sont signalées. Les noms de genres bruts ou normalisés de plus de 256 octets UTF-8 sont omis et comptés comme métadonnées limitées ; un tag direct rejeté n’est pas remplacé par l’union des genres de l’album. Les noms normalisés sont mis en cache et partagés, et les profils bornés de labels sont préparés une fois par album sélectionné.

Les cooccurrences locales complètent ce socle : genres conjoints d’une piste de coût de base 140, contextes d’albums 220 et d’artistes 240. Un même ensemble de genres répété dans un album ne compte qu’une fois. Chaque piste sans album contribue avec son propre ensemble de genres. Les associations d’albums/artistes demandent au moins deux contextes et ne peuvent pas créer de raccourci entre styles établis dont la distance préalable dépasse 300. Pour deux genres vus ensemble `c` fois, de fréquences `fA` et `fB`, le score entier de Dice est `s = floor(1000 × 2c / (fA + fB))`. Le lien coûte `base + floor(180 × (1000 − s) / 1000)` ; le lien le plus court est retenu.

Les plus courts chemins sont calculés par Dijkstra, avec une distance plafonnée à 1000. Deux genres déconnectés ont une distance de 1000 ; un genre manquant donne un résultat inconnu. Pour des pistes multigenres, la distance vaut un quart de trois fois la distance de la paire la plus proche, augmenté de la moyenne des distances au genre le plus proche dans les deux directions. Un enregistrement hybride peut donc servir de passerelle sans qu’un seul tag commun équivaille à une similarité totale.

### Candidats et pondération

Chaque étape examine au plus 96 candidats : jusqu’à six pour chacun des douze groupes de genres actifs les plus proches, huit sans genres et seize issus de toute la sélection restante, selon des priorités déterminées par la graine. Si la piste actuelle n’a pas de genres, les candidats viennent de la sélection restante. Le candidat connu le plus proche définit une bande locale de sa distance plus 60, plafonnée au pas préféré maximal de 300. Sans pas préféré disponible, des candidats plus éloignés restent possibles et la rupture est enregistrée.

Le poids entier de base est `(1100 − distance)²`. Une distance inconnue vaut 600 uniquement pour cette pondération. Un label commun ajoute 10 % et une collaboration connue entre artistes ajoute 12,5 %. Un écart inférieur à cinquante ans ajoute jusqu’à 10 % si les deux années de parution sont connues. Dans les anciens catalogues, une année inconnue peut être enregistrée à zéro. Ces ajustements ne rendent jamais éligible un candidat extérieur à la bande de genres choisie.

Les artistes des cinq dernières occurrences et les albums des trois dernières subissent des pénalités souples dépendant de leur ancienneté. Une identité de piste récemment jouée voit son poids divisé par seize, ce qui conserve les doublons volontaires de playlist tout en tendant à les espacer. Une anticipation d’une étape divise aussi le poids d’un candidat par seize lorsqu’aucun groupe de genres restant ne permet un pas suivant préféré. Tous les poids restent positifs : aucun artiste, album ou morceau n’est exclu.

### Reproductibilité et limites

Les deux modes utilisent SplitMix64 et un tirage entier par rejet ; Fisher–Yates produit les priorités initiales. Une même sélection, les mêmes métadonnées de catalogue, graine et version d’algorithme reproduisent l’ordre sur chaque plateforme. Chaque cycle de répétition complète incrémente la graine modulo 2⁶⁴ de `0x9e3779b97f4a7c15` ; smart tient compte de la dernière occurrence précédente pour choisir son ouverture. Retaguer, modifier la sélection, intervenir pendant la lecture ou changer de version d’algorithme peut modifier le résultat.

Le graphe est borné et le calcul des candidats ne construit pas de matrice de distances entre toutes les pistes. Le moteur prépare les métadonnées avant l’audio et les réutilise entre cycles. Les plus courts chemins peuvent traverser des genres sans enregistrement sélectionné : ces nœuds influencent la distance mais n’ajoutent jamais de morceaux. La mémoire des artistes/albums couvre le plan actuel ; une frontière de répétition ne fournit que la dernière occurrence du cycle précédent. Le moteur privilégie des voisinages cohérents sans imposer une dérive chronométrée ni trouver un trajet optimal entre tous les styles. Tags personnalisés ou incohérents, absence de morceaux intermédiaires et échantillonnage borné des candidats limitent ses déductions. Il ne calcule qu’un ordre ; il ne modifie ni fichiers, ni tags, ni métadonnées stockées du catalogue.

## Position de lecture

La lecture dans le Terminal affiche le morceau courant, la position écoulée et la durée totale, avec une barre de progression et un pourcentage. La position reste figée pendant une pause. Après un déplacement, Aède ajoute le décalage source au temps joué avant d’arrondir le résultat à la milliseconde. La dernière position d’écoute reste affichée jusqu’à ce qu’une trame de sortie complète soit disponible pour la piste ou la répétition suivante. La progression animée est réservée au Terminal et reste visible avec `--lyrics`.

Avec la sortie native, la position suit les compteurs de trames consommées, attribuées à l’occurrence courante plutôt qu’au morceau décodé en avance. Avec ffplay, `~` signale une estimation fondée sur le temps de lecture actif ; la mise en tampon et les blocages de sortie peuvent réduire sa précision. Aucune de ces horloges ne mesure la latence physique du périphérique. La durée totale vient d’abord des métadonnées du fichier. En fin de piste, Aède additionne les trames source sautées lors du déplacement et les trames décodées ensuite, puis arrondit le total à la milliseconde inférieure. Une durée indisponible apparaît sous la forme `--:--`, sans pourcentage. Une durée totale trop courte limite la barre, sans masquer la position écoulée observée.

Quand l’estimation ffplay atteint la fin de l’audio envoyé, elle repart de cette trame à l’arrivée du PCM suivant. La progression, les paroles, le spectre et les commandes de lecture suivent cette estimation. Au raccord, Suivant, Précédent et le déplacement relatif ciblent encore l’occurrence précédente jusqu’à la première trame estimée lue du morceau suivant.

## Spectre dans le Terminal

La lecture dans le Terminal affiche un spectre Rétro à douze bandes larges et segmentées, des basses fréquences à gauche aux hautes fréquences à droite. Il regroupe les 24 bandes d’analyse existantes pour l’affichage, sans changer l’analyse ni le son. Chaque colonne se remplit depuis le bas avec la couleur d’accent de Phémios. Les nouvelles mesures FFT actualisent les repères de crête. Leur baisse suit les trames consommées et leur seuil de visibilité est celui du premier segment.

La FFT s’exécute hors du callback audio. Ses instantanés attendent la même horloge de trames consommées que la progression : les échantillons en tampon n’animent donc plus les barres en avance sur la sortie native. Les enchaînements compatibles conservent les fenêtres d’analyse partielles et les crêtes ; déplacements, sauts et réinitialisations de sortie les écartent. La latence du périphérique et du mixeur reste inconnue ; ffplay utilise l’estimation signalée par la progression. À 48 kHz, une fenêtre de 2048 trames représente environ 43 ms, avec au plus 256 trames supplémentaires (environ 5 ms) pour son horodatage, puis un rafraîchissement du Terminal toutes les 50 ms. Ces intervalles logiciels ne garantissent pas une latence de bout en bout mesurée. Au plus 256 instantanés attendent la consommation ; un excès exceptionnel écarte les plus anciens sans retarder l’audio. La largeur du Terminal est vérifiée une fois par seconde. Le rendu reste sur le thread producteur : un Terminal bloqué ou une connexion SSH lente peut retarder l’audio lorsque le tampon de sortie est épuisé.

La largeur des bandes suit celle du Terminal. Un Terminal étroit regroupe les bandes au lieu de faire déborder l’affichage. `--no-color` ou `NO_COLOR` conserve les blocs et repères de crête en monochrome. Une sortie redirigée n’affiche pas de spectre animé ; `--lyrics` le remplace par les passages de paroles.

Pour examiner les dépassements, consulter les mesures de sortie et les interventions du garde. L’animation n’ajoute aucune égalisation ni autre traitement audio.

## Paroles pendant la lecture

`--lyrics` affiche le passage LRC actif lorsqu’il change, à la place du spectre. Pour un même horodatage, jusqu’à quatre lignes contenant des mots s’affichent dans l’ordre du texte. Un passage efface les mots actifs quand toutes ses lignes sont vides. Les paroles sans horodatage donnent un aperçu de quatre lignes une fois par occurrence. Les paroles absentes ou invalides sont signalées sans arrêter la musique. Les lignes longues sont coupées à la largeur du Terminal. Les passages défilent avec la lecture.

Un tag de paroles non vide est prioritaire sur le `.lrc` adjacent. Pour une piste sélectionnée dans une image de données ou un CUE, les paroles viennent des tags complets de ce membre dans le catalogue ; leur absence ne sélectionne pas les paroles ni le fichier adjacent de la source physique. Un ancien catalogue sans preuve de date précise et une sélection SACD individuelle interdisent aussi ce repli : l’affichage signale les paroles indisponibles et crée une visite vide, sans conserver les mots précédents. La lecture accepte au plus 256 Kio de texte source et 1 Mio après expansion des horodatages. Les informations du catalogue doivent toujours correspondre au fichier audio ; les fichiers lus directement sont examinés à nouveau. Aucun appel à LRCLIB ou à un autre service n’est effectué. Utiliser [fetch --lyrics](fetch.md) séparément pour récupérer les paroles manquantes, ou [track --lyrics](track.md) pour consulter le texte complet. Une sortie redirigée refuse `play --lyrics` ; la lecture sans cette option reste disponible.

Pour un fichier entier du catalogue dépourvu de paroles dans ses tags et de chemin LRC enregistré, la lecture cherche un fichier LRC voisin du même nom. L’extension `.lrc` en minuscules est prioritaire, et les variantes comme `.LRC` sont reconnues sans nouveau scan.

Avec la sortie native, les paroles suivent les compteurs de trames consommées, en ajoutant la position du déplacement initial. Elles restent figées pendant une pause et se recalculent après un redémarrage, un déplacement ou un changement de piste. Les enchaînements compatibles et les répétitions naturelles conservent l’horloge de sortie tout en créant une nouvelle occurrence de paroles. Cela évite d’afficher le morceau suivant simplement parce que son décodage a commencé. L’anticipation des paroles contient au plus 64 occurrences ; si des morceaux très courts atteignent cette limite avant leur émission par le rééchantillonneur, Aède termine le groupe de traitement et attend la consommation audio. Le flux de sortie reste ouvert, mais les queues des filtres et les arrondis de conversion redémarrent à cette frontière exceptionnelle. La latence du périphérique et de l’hôte n’est pas mesurée : aucun alignement avec le son physique au DAC n’est garanti. Avec ffplay, le temps de lecture actif fournit une estimation annoncée explicitement ; la mise en tampon et les blocages de sortie peuvent réduire sa précision.

L’[API native des paroles](../server/playback.md) fournit à Phémios ou à un autre client autorisé une ressource de texte horodaté distincte. Le client suit sa propre position de présentation audio, ses pauses et ses déplacements. Les paroles ne sont pas insérées dans les paquets PCM ; cette API n’active pas les méthodes distinctes de paroles Subsonic.

## Intégrité audio FLAC pendant la lecture

Pour les sources FLAC, Aède compare l’audio décodé au MD5 stocké dans STREAMINFO pendant la même passe de décodage progressif. La comparaison utilise les échantillons entiers d’origine, avant conversion en flottants, normalisation, réduction des canaux, rééchantillonnage ou correction de tonalité. Elle ne modifie ni le fichier ni son son, ne prédécode pas tout le morceau et ne relance pas l’analyse complète de FlacCompagnon. Un résultat d’analyse précédent ne dispense pas de contrôler la source actuellement ouverte.

La vérification n’est concluante que lorsque la source complète atteint sa fin. Arrêter ou passer au morceau suivant avant cette fin laisse le contrôle en attente. Un déplacement décode progressivement le début écarté : atteindre ensuite la fin peut donc vérifier toute la source ; l’audio sauté reste absent de l’historique et de la mesure de volume. Un MD5 entièrement nul signifie qu’aucune signature n’est disponible : la lecture reste permise sans verdict vérifié. Une discordance produit un diagnostic de décodage, arrête la file et empêche de considérer l’écoute comme terminée normalement ou de sauver une nouvelle mesure complète de volume. Les écoutes précédemment terminées restent valides ; la durée soumise ou confirmée du morceau en erreur correspond à une écoute incomplète. Aucun verdict d’intégrité n’est écrit dans le catalogue.

Lorsque le décodage de compatibilité utilise FFmpeg, une erreur de décodage signalée arrête la lecture en cours, même si une partie du morceau a déjà été jouée.

Ce contrôle vérifie la cohérence de l’audio décodé, pas la qualité du mastering ni son authenticité. Le serveur ne décode pas les transferts FLAC originaux vers les clients Subsonic. Les rendus WAV partagés et MP3/AAC facultatifs utilisent le décodeur complet avec ses contrôles, comme la lecture locale et le PCM distant natif. Voir le [guide d’intégrité](../../integrity.md#flac-audio-md5-during-playback) pour son périmètre exact et les limites du codec.

## Résultat et erreurs

Le terminal affiche album et nom de fichier numéroté, spectre Rétro (ou passages de paroles avec `--lyrics`), étapes DSP actives, marges de normalisation/correction et mesures de sortie. Le compteur observe le PCM protégé soumis à la sortie avant dither/conversion de périphérique, pas le son mesuré au haut-parleur. Lire la source de normalisation et les interventions du garde pour comprendre un changement de niveau. La fin suit le mode de répétition choisi. Décodeur/sortie absent, disposition de canaux inconnue, playlist mal formée ou erreur de décodage/sortie produisent un diagnostic ; des écoutes terminées peuvent être déjà sauvées. Une sous-alimentation de périphérique est distincte d’un problème de tag. Le guide DSP précise les limites de mesure.

## Pour continuer

[track](track.md), [analyze](analyze.md), [history](history.md).

Guide détaillé existant : [design/playback.md](../../design/playback.md).

## Sortie locale et appareils réseau

La lecture ordinaire utilise CPAL en priorité sur macOS, Windows et Linux glibc lorsqu’un appareil compatible peut être ouvert. ffplay sert de repli automatique/explicite et de sortie pour le binaire musl statique. `AEDE_AUDIO_BACKEND=native aede play /chemin/vers/morceau.flac` exige la sortie native et signale le problème au lieu de changer de sortie. Le mode strict dispose de la route ALSA directe Linux décrite plus haut. L’historique des écoutes sur la sortie native suit le compteur logiciel de trames consommées. Vérifier la lecture physique au DAC demande une mesure distincte.

Lorsque le DSP conserve les canaux source, le lecteur natif peut utiliser une configuration PCM huit canaux compatible pour préserver les enceintes, ou réduire le signal vers une sortie PCM stéréo disponible. Les configurations huit canaux hors PCM sont écartées à cette étape.

Pour un appareil SlimProto, UPnP AV ou OpenHome, utiliser la [diffusion vers un appareil](../server/devices.md). Les premiers profils transmettent les originaux encodés que l’appareil décode ; sortie CPAL locale et DSP serveur restent des fonctions distinctes.
