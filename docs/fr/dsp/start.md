# Comprendre le traitement audio d’Aède

DSP signifie **traitement numérique du signal** : des calculs sur le son pendant la lecture. Le DSP actuel change le flux de lecture, jamais le fichier original ni ses tags. Il ne remplace pas le volume d’écoute. La commande locale `aede play` démarre sans effets ; `--playback=dsp` ou des effets explicites non neutres choisissent le traitement partagé. Son mode bit-perfect strict utilise plutôt des échantillons source typés et un chemin exact sans traitement. La route PCM native authentifiée garde son contrat distinct de PCM traité.

Phémios donne accès au DSP partagé pendant l’écoute, avec égaliseur paramétrique et graphique, préampli, protection true peak, convolution et crossfeed casque. Consultez [les mesures de réactivité et les résultats du banc](effects.md#réactivité-mesurée-en-lecture).

## Trois modes de lecture locale

La [liste des formats compatibles](formats.md) couvre FLAC32/Ogg FLAC, PCM, ALAC/AAC, codecs MPEG/Ogg, APE, WavPack, Musepack, DSD/DST, ISO SACD et Matroska. Elle distingue décodage, DSP et sortie périphérique. Les ajouts récents nécessitent une version de l’application et du moteur qui les inclut.

Ces schémas représentent des échantillons PCM synthétiques, pas une mesure du périphérique. Ils décrivent `aede play` en local ; les clients réseau gardent leurs contrats de lecture distincts.

| Mode | Illustration du signal | Comportement |
| --- | --- | --- |
| **Sans effets** — par défaut, `without-effects` | ![Échantillons sans correction choisie ; une adaptation à la sortie reste possible.](../../../site/assets/audio/without-effects.svg) | Normalisation et tonalité choisies désactivées. Privilégier la fréquence source et des échantillons exacts ; signaler les adaptations nécessaires de fréquence, canaux ou précision. Ce n’est pas une garantie bit-perfect stricte. |
| **Bit-perfect strict** — `bit-perfect` | ![Valeurs PCM, fréquence et ordre des canaux identiques dans le chemin logiciel strict.](../../../site/assets/audio/bit-perfect.svg) | Préserver les échantillons des sources admises sans étape de modification. Refuser les sources ou sorties incompatibles ; exiger un périphérique explicitement choisi. |
| **DSP** — `dsp` | ![Les corrections de niveau et de tonalité modifient volontairement les échantillons PCM.](../../../site/assets/audio/dsp.svg) | Appliquer la normalisation et la tonalité choisies, avec marge, protection de sortie et conversion si nécessaire. Conserver les fichiers originaux intacts. |

Le profil strict accepte le FLAC natif et le WAV PCM entier, 16/24/32 bits mono/stéréo. Il utilise ALSA directe sur Linux glibc ou le moteur entier exclusif partagé pour un périphérique USB CoreAudio admissible choisi explicitement sur macOS. Windows et les builds musl statiques ne disposent pas de route stricte admise. Les tests logiciels ne qualifient ni l’exécution sur le périphérique ni l’identité numérique physique ; les validations de plateforme et par retour numérique restent à effectuer. Voir [modes de lecture et sortie stricte](../cli/play.md#playback-policies-and-strict-output) pour les commandes, la découverte des sorties et les limites.

Le MD5 audio FLAC présent est contrôlé dans **les trois modes**, sur les entiers originaux décodés avant tout DSP. Son verdict nécessite un décodage complet et ne certifie pas la sortie du périphérique ; suivre [le schéma MD5 et les états de vérification](../integrity.md#flac-audio-md5-during-playback).

## Suivre un échantillon jusqu’à la sortie

1. Le décodeur transforme l’audio du fichier en PCM : une suite de nombres appelés échantillons. Une trame contient un échantillon par canal ; en stéréo, gauche et droite avancent ensemble.
2. Un agencement multicanal connu peut être ramené en stéréo, sans LFE, avec une réduction prudente du niveau.
3. La sortie native choisit format/fréquence compatibles ; au besoin, un convertisseur à bande limitée change la fréquence en conservant son état.
4. Une décision fixe de normalisation par piste/album ajuste le niveau, dans la limite permise par les crêtes.
5. Les réglages larges de graves/aigus appliquent leur correction, avec une marge supplémentaire en cas de hausse.
6. Une protection finale borne les valeurs dépassant la pleine échelle et compte ses interventions.
7. Les indicateurs observent le PCM transmis ; la sortie l’envoie au périphérique. En entier natif DSP, un dither TPDF accompagne la quantification ; en flottant, cette conversion est contournée.

Cet ordre décrit le chemin DSP. Sans effets contourne normalisation et tonalité choisies, privilégie la fréquence source et évite le dither lorsqu’un échantillon entier natif est exactement représentable ; conversion/réduction de canaux/protection nécessaires peuvent rester actives et sont signalées. Le mode strict contourne toute modification et refuse les sources ou sorties incompatibles. La capture du volume manquant en DSP observe le **PCM source avant traitement**, pour ne pas mesurer son propre gain/égalisation comme source. Les mesures de sortie voient le PCM transmis **avant** conversion du périphérique. Elles ne mesurent pas vos enceintes.

La [route PCM native](../server/playback.md) par défaut décode la source, ramène les canaux connus en stéréo, convertit la fréquence au besoin et applique normalisation, tonalité/marge et protection finale. Son mode interactif explicite à canaux natifs conserve les dispositions admises jusqu’à huit canaux ; les clients natifs négocient séparément la sortie du périphérique. Son client gère le périphérique audio et sa conversion finale. Lecture d’une piste et files finies réutilisent les données de volume existantes sans apprendre de nouvelles mesures ; les transitions compatibles partagent l’état de traitement. [Subsonic/OpenSubsonic](../server/subsonic.md) transfère le fichier audio encodé original sans DSP serveur ; son client gère le décodage et ses éventuels traitements de lecture.

Un profil DSP partagé ajoute les traitements optionnels des canaux source avant placement, puis EQ de sortie, convolution et crossfeed stéréo avant protection finale. Ces étapes utilisent le même cœur que la préécoute native ; voir les [effets partagés](effects.md).

## Effets du client natif et transitions

Le DSP partagé fournit protection true peak, convolution WAV et crossfeed casque optionnels dans Phémios, ainsi que le fondu enchaîné DSP natif. Ces fonctions sont implémentées dans les sources, désactivées par défaut ; elles ne créent pas de nouvelles options CLI. Voir [les effets natifs](effects.md).

Les rampes des commandes PCM se règlent de 0 à 100 ms, avec 5 ms par défaut, indépendamment de normalisation et tonalité. La CLI expose `--ramp-ms`, Phémios les Réglages de lecture. Zéro désactive le lissage ; jonctions naturelles compatibles et DoP restent distincts.

## Les réglages actuels

```sh
aede play "Un Album"
aede play "Un Album" --playback dsp
aede play "Un Album" --normalize album --bass 3 --treble -2
aede play /chemin/vers/morceau.flac --normalize off --bass 0 --treble 0
```

Remplacez noms/chemins par les vôtres. Le défaut local désactive normalisation et tonalité. En DSP, la normalisation automatique utilise album pour un album catalogué, track sinon ; `--normalize off|track|album` change ce choix. Track/album explicite ou graves/aigus non nuls implique DSP si le mode n’était pas précisé, et produit un conflit avec without-effects/bit-perfect explicite. Graves/aigus acceptent chacun −12 à +12 dB, avec zéro par défaut. Zéro contourne exactement les filtres ; normalize off seul **ne désactive pas** une tonalité explicitement choisie ni la protection ordinaire.

`--dsp-profile FILE` charge le profil partagé : cible LUFS, fréquence/qualité/tampon de sortie, égaliseur, convolution, crossfeed et protection true peak. `--dsp-preset ID` sélectionne un préréglage partagé à la place ; ces deux entrées sont incompatibles. `aede presets` gère la bibliothèque locale commune et les opérations AutoEq explicites. La CLI ne possède pas d’éditeur de courbe interactif ni d’interrupteur de dither arbitraire ; les paramètres du profil ne sont pas des options séparées à deviner. La [référence play](../cli/play.md) couvre sélections et options ; les [diagnostics de sortie](output.md) montrent ce qui a réellement été exécuté.

Pour le DSD, `--dsd-pcm-rate 88200|176400|352800` choisit le profil de conversion en PCM avant l’adaptation au périphérique. Les fichiers PCM ordinaires conservent leur fréquence décodée et leurs mesures. Voir [les trois fréquences DSD](resampling.md#dsd-distinguish-three-clocks).

## Choisir votre question

| Question | Guide |
| --- | --- |
| Quels fichiers puis-je ouvrir ? | [Formats compatibles](formats.md). |
| Comment régler la rampe des commandes ? | [Continuité](continuity.md) et [effets natifs](effects.md). |
| Où sont FIR, crossfeed et limiteur ? | [Effets Phémios natif](effects.md). |
| Pourquoi deux albums ont-ils des niveaux différents ? | [Normalisation](normalization.md) et [mesures](measurements.md). |
| Comment ajuster graves ou aigus ? | [Tonalité](tone.md) et [marge de niveau](headroom.md). |
| Que devient un fichier 5.1 ? | [Canaux](channels.md). |
| Pourquoi la sortie passe-t-elle de 96 à 48 kHz ? | [Conversion de fréquence](resampling.md). |
| Les échantillons entiers sont-ils transmis intacts ? | [Modes de lecture](../cli/play.md#playback-policies-and-strict-output) et [sortie entière](dither.md). |
| Les transitions d’album sont-elles gapless ? | [Lecture continue](continuity.md). |
| Que signifient les barres animées ? | [Spectre](spectrum.md). |
| Quels effets Premium pourrait-il ajouter ? | [Futur Premium](premium.md). |

Les diagrammes interactifs du site utilisent des signaux synthétiques pédagogiques. Ce ne sont ni des mesures de votre matériel ni des commandes du DSP audio. La validation technique figure dans la [revue DSP](../../coding/dsp-review.md) et la [conception de lecture](../../design/playback.md).
