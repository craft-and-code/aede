# Effets optionnels dans Phémios natif

Aède possède le profil partagé, les algorithmes, les préréglages et la validation utilisés par Phémios natif et la préécoute FlacCompagnon. La CLI charge le même document avec `--dsp-profile FILE` ou un profil enregistré avec `--dsp-preset ID`. Les effets optionnels demandent un profil qui les active et une application/un moteur contenant les sources correspondantes ; cela ne met pas à jour les Apps installées et ne fixe pas une future tarification Premium.

## Réglages disponibles

| Réglage | Comportement |
| --- | --- |
| Égaliseur | De 1 à 32 bandes paramétriques, huit neutres au départ, ou modes graphiques à 10/15/31 bandes. Gauche/droite liés ou indépendants, activation individuelle et fréquence/gain/Q. L’éditeur commun propose des points fréquence/gain déplaçables et des poignées de largeur Q. Les fréquences actives restent sous Nyquist à la sortie. |
| Compensation de niveau après EQ | Estimation fixe optionnelle liée en stéréo, calculée sur la réponse des filtres et bornée à ±12 dB. Ce n’est pas une mesure du loudness du programme ; marge et protection restent prioritaires. |
| Gain préventif | Utilise les crêtes source FlacCompagnon à jour lorsqu’elles sont disponibles, avec réserves prudentes pour tonalité, égalisation paramétrique, réponse impulsionnelle et crossfeed. L’absence de mesure reste explicite. |
| Protection true peak | Un gain lié sur tous les canaux de sortie admis, plafond −1 dBTP par défaut, réglable de −24 à −0,1 dBTP. Reconstruction des crêtes 8×, anticipation de 5 ms et relâchement de 100 ms. Cette anticipation est distincte de la rampe de commande. |
| Convolution WAV | Impulsion locale mono ou stéréo indépendante, PCM/flottante, au plus 1 Mio et 65 536 coefficients par canal après adaptation. Gain, retard initial et fin du filtre conservés ; aucune mesure automatique de pièce ni normalisation de l’impulsion. |
| Crossfeed casque | Apport casque stéréo avec intensité, coupure, atténuation opposée, compensation directe, délai supplémentaire de 0–2 000 µs et pente de 6/12/24 dB par octave. Profils léger/référence/fort ; l’intensité zéro contourne exactement le traitement. Ce n’est ni un rendu binaural/HRTF ni une détection automatique du casque. |
| Chevauchement des pistes | Fondu enchaîné DSP natif optionnel, de 0 à 10 secondes. Zéro conserve les jonctions naturelles compatibles sans chevauchement. |

L’éditeur commun recherche/télécharge explicitement des profils AutoEq préparés, importe du texte local et gère la bibliothèque locale commune de préréglages avec import/export. La correction guidée accepte une amplitude REW/FRD importée ou une capture microphone explicite sur l’enceinte choisie, une calibration facultative et un aperçu avant application. Elle prépare une EQ paramétrique relative, pas une IR mesurée de pièce ni une correction de phase. Voir le [contrat de correction partagé](../../design/room-correction.md).

Choisissez DSP pour activer ces effets. Sans effets, DoP à bits originaux, Audio CD et HQPlayer conservent leurs routes distinctes. Normalisation, graves/aigus et préampli sont capturés pour chaque visite préparée ; le profil avancé est capturé à l’ouverture de la sortie native. Les changements compatibles EQ/FIR/crossfeed utilisent des transitions de filtres préparées en direct. Les graves, aigus et préampli utilisent une transition source couplée avec la normalisation et le routage capturés ; la normalisation, les E/S et le limiteur exigent une réouverture si modifiés. Le PCM déjà en file précède une mise à jour admise.

Convolution et anticipation des crêtes ajoutent un retard de traitement borné, sans inventer de trames source. Les jonctions naturelles compatibles conservent l’historique des filtres et la fin du programme restitue la queue de l’impulsion. La position source n’avance pas pendant cette queue.

## Les rampes PCM sont indépendantes

`--ramp-ms N` dans la CLI et les transitions PCM de Phémios acceptent un entier de 0 à 100 ms, avec 5 ms par défaut. Zéro désactive la rampe des commandes. Elles concernent les débuts/reprises/pauses/arrêts explicites, y compris le PCM sans effets et les CD locaux dans Phémios. Elles n’ajoutent pas de fondu aux jonctions naturelles compatibles, ne traitent pas les mots DoP et ne changent pas l’admission bit-perfect stricte. L’option CLI explicite exige la sortie native ; ffplay forcé, DoP et bit-perfect strict la refusent.

Phémios applique une nouvelle valeur à la prochaine ouverture de sortie ; pause/reprise conservent la valeur capturée pour la sortie actuelle. La [continuité](continuity.md) explique le tampon borné et la distinction avec fondu enchaîné et anticipation du protecteur.

## Les différents délais

La rampe des commandes évite une discontinuité de gain au démarrage ou à l’interruption. L’anticipation de 5 ms du protecteur attend des échantillons futurs pour limiter une crête. Le processeur avancé adoucit aussi les changements de volume sur 5 ms. Enfin, le tampon PCM constitue une réserve contre les retards du décodage. Modifier `--ramp-ms` ou sa préférence Phémios ne modifie pas ces autres durées.

La convolution conserve le retard et la queue de l’impulsion choisie. Ces délais ne sont pas une mesure de latence du DAC et ne créent pas de durée source supplémentaire. Une sortie à davantage de hertz contient davantage de trames pour une même durée ; voir [fréquences DSD et sortie](resampling.md#dsd-distinguish-three-clocks).

## Lire les diagnostics

Phémios distingue les réglages souhaités du traitement actif, les crêtes préventives connues/inconnues, la réduction true peak et les interventions du garde-fou d’échantillons. Une intervention du garde-fou est une protection d’écrêtage, pas une mesure de limiteur true peak. Les mesures précèdent rampes de commande, dither entier, mélangeur système et DAC.

Les vérifications logicielles comprennent convolution directe de référence, mesures de crêtes indépendantes, entrées continues/découpées, impulsions invalides et changement de compte. Elles n’établissent ni fidélité physique du DAC ni préférence d’écoute. Le [contrat technique](../../design/playback-effects.md) décrit algorithmes, limites et qualification.

## Crossfeed avancé et retours DSP

L’éditeur de profil commun propose la coupure, l’atténuation du canal opposé, la compensation directe liée/manuelle et les profils léger/référence/fort. Les échantillons du modèle de référence et le bypass exact à zéro sont conservés. L’inspection IR présente les fréquences et longueurs originales/préparées, le délai d’adaptation, le silence conservé, l’enveloppe impulsionnelle et la réponse en amplitude réelle. Les retours du PCM produit montrent le RMS exponentiel sur 100 ms, les crêtes accumulées, les gains locaux appliqués, la marge préventive, la réduction du limiteur et les compteurs de tampon/traîne logiciels. Ils peuvent précéder l’écoute selon la file de sortie. Les modifications de filtres compatibles utilisent la transition partagée ; les réglages incompatibles s’appliquent à la prochaine ouverture de sortie. Voir `aede presets inspect ID RATE`.

Les routes clientes natives conservent les dispositions reconnues jusqu’au 7.1 ou se replient en stéréo. Crossfeed, EQ de sortie gauche/droite actif indépendant et IR de sortie stéréo exigent un bus DSP stéréo ; les réglages individuels des enceintes passent par l’étage source partagé. Un programme stéréo sur une interface uniquement huit canaux conserve ses effets stéréo et les sorties inutilisées silencieuses. Ordre matériel des enceintes et validation acoustique restent à qualifier.
