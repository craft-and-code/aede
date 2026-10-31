# Effets optionnels dans Phémios natif

Le DSP partagé Aède implémente ces effets, exposés dans les Réglages de lecture de Phémios. Ils sont désactivés par défaut et nécessitent une application native et un moteur Aède qui incluent les modifications vérifiées. Leur implémentation ne fixe pas une future tarification Premium. La CLI et l’aperçu FlacCompagnon n’acquièrent pas ces commandes simplement parce qu’ils partagent la bibliothèque.

## Réglages disponibles

| Réglage | Comportement |
| --- | --- |
| Égaliseur paramétrique | De 1 à 32 bandes sélectionnées, huit bandes neutres au départ. Cloche/plateau/passe-haut/passe-bas/coupe-bande, activation individuelle, fréquence, gain lorsque pertinent et Q. Les bandes masquées sont conservées ; les fréquences actives restent sous Nyquist à la sortie. |
| Gain préventif | Utilise les crêtes source FlacCompagnon à jour lorsqu’elles sont disponibles, avec réserves prudentes pour tonalité, égalisation paramétrique, réponse impulsionnelle et crossfeed. L’absence de mesure reste explicite. |
| Protection true peak | Gain stéréo lié, plafond −1 dBTP par défaut, réglable de −24 à −0,1 dBTP. Reconstruction des crêtes 8×, anticipation de 5 ms et relâchement de 100 ms. Cette anticipation est distincte de la rampe de commande. |
| Convolution WAV | Impulsion locale mono ou stéréo indépendante, PCM/flottante, au plus 1 Mio et 65 536 coefficients par canal après adaptation. Gain, retard initial et fin du filtre conservés ; aucune mesure automatique de pièce ni normalisation de l’impulsion. |
| Crossfeed casque | Apport modéré et filtré du canal opposé, de zéro à l’intensité maximale du profil modéré. Zéro le contourne exactement ; ce n’est pas une spatialisation binaurale/HRTF. |
| Chevauchement des pistes | Fondu enchaîné DSP natif optionnel, de 0 à 10 secondes. Zéro conserve les jonctions naturelles compatibles sans chevauchement. |

Choisissez DSP pour activer ces effets. Sans effets, DoP à bits originaux, Audio CD et HQPlayer conservent leurs routes distinctes. Normalisation, graves/aigus et préampli sont capturés pour chaque visite préparée ; le profil avancé est capturé à l’ouverture de la sortie native. Relancez explicitement la lecture pour appliquer un changement de profil avancé à la sortie.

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

L’éditeur de profil commun propose la coupure, l’atténuation du canal opposé, la compensation directe liée/manuelle et les profils léger/référence/fort. Les échantillons du modèle de référence et le bypass exact à zéro sont conservés. L’inspection IR présente les fréquences et longueurs originales/préparées, le délai d’adaptation, le silence conservé, l’enveloppe impulsionnelle et la réponse en amplitude réelle. Les retours du PCM produit montrent le RMS exponentiel sur 100 ms, les crêtes accumulées, les gains locaux appliqués, la marge préventive, la réduction du limiteur et les compteurs de tampon/traîne logiciels. Ils peuvent précéder l’écoute selon la file de sortie. Les réglages s’appliquent à la prochaine ouverture de sortie. Voir `aede presets inspect ID RATE`.
