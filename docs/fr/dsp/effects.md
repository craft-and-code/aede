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

## Réactivité mesurée en lecture

En stéréo dans Phémios, la réserve principale conserve du PCM décodé avant l’application des réglages. Le lecteur prépare une courte file de son traité pour le périphérique. Le tampon de réception garde ainsi sa fonction même quand on ajuste l’égaliseur ou le préampli en cours de lecture. Le lecteur prolonge la réserve de sortie lorsqu’un filtre coûteux doit être préparé, par exemple à l’import d’une longue réponse impulsionnelle.

| Tampon | Réglage | BlackHole, avant → après | Apogee Duet 3, avant → après |
| --- | --- | --- | --- |
| 100 ms | Égaliseur | 107,0 → 47,6 ms | 110,7 → 49,4 ms |
| 100 ms | Préampli | 150,4 → 57,6 ms | 158,6 → 61,4 ms |
| 500 ms | Égaliseur | 508,1 → 46,9 ms | 509,3 → 49,4 ms |
| 500 ms | Préampli | 551,8 → 57,2 ms | 557,0 → 59,7 ms |

Le tableau indique le délai médian entre la commande reçue par le lecteur natif et le premier 1 % d’une variation d’amplitude de 6 dB. Les prises utilisent une porteuse de 2 kHz à 96 kHz, le retour numérique BlackHole et la boucle analogique de la Duet 3. Sur la Duet, les 16 changements atteignent 99 % de la variation en 66 à 73 ms. Le temps du geste dans l’interface ne figure pas dans ces valeurs.

## Ce que le banc vérifie

Le [banc de mesure REW](bench-rew.md) montre les formes d’onde à la source, à la sortie du DSP et au retour analogique, ainsi que le protocole utilisé pour comparer les trois.

- **Réponse des réglages.** Sur la Duet à 48 kHz, l’écart maximal entre les réponses analogiques et numériques relatives au profil neutre est de 0,005 dB entre 20 Hz et 20 kHz, pour les profils de tonalité, de gain et d’EQ mesurés. Cette mesure décrit la précision de la correction appliquée.
- **Lecture neutre.** Sur BlackHole à 96 kHz et au gain unité, 9 216 000 valeurs de la source stéréo PCM 24 bits ont été retrouvées exactement. Les mesures des profils actifs comparent la modification attendue. Le [mode bit-perfect strict](output.md#bit-perfect-acceptance-evidence) obéit à un contrat de sortie distinct.
- **Enchaînement et variations rapides.** À 96 kHz fixes, les deux raccords d’une file 48 → 96 → 48 kHz correspondent au rendu de référence sur BlackHole. Les séries de 242 réglages rapides sur BlackHole et sur la Duet passent sans trame manquante ni blanc détecté.
- **Convolution.** Après optimisation, quatre prises BlackHole vérifient l’activation puis le retrait d’une impulsion unité de 65 536 coefficients sur les deux tailles de tampon. Cette impulsion permet de comparer chaque échantillon au PCM d’origine à charge de convolution maximale.

Ces résultats viennent d’un Mac et de deux trajets de mesure, l’un virtuel et l’autre en boucle analogique. Ils s’appliquent aux versions qui intègrent ce traitement. Les mesures de [continuité](continuity.md) complètent les compteurs du lecteur. Sur la Duet, quinze prises à 96 kHz stabilisés passent sans saut de phase, dont dix dans Phémios à DSP fixe. Le phénomène réapparaît en CoreAudio direct après une bascule de 48 à 96 kHz, y compris lorsque les utilitaires Apogee sont quittés. Le banc localise ainsi le phénomène sur le trajet de la Duet et laisse ouverte la part du pilote USB et des convertisseurs.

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
