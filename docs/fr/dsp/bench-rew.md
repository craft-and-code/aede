# Mesurer le DSP avec Room EQ Wizard

Le banc d’Aède utilise les signaux de référence de Room EQ Wizard (REW) pour vérifier la réponse des filtres, mesurer la réactivité des réglages et repérer les écarts avant de modifier le moteur. REW génère les signaux et sert à examiner les prises. Aède exécute le DSP et Phémios pilote la lecture pendant les essais interactifs. [Room EQ Wizard](https://www.roomeqwizard.com/)

## Suivre le signal avant et après traitement

1. Générer et exporter un WAV de référence dans REW. Le banc utilise notamment des balayages, des sinus, des signaux carrés et des multitons.
2. Rendre le même fichier avec le profil DSP choisi. Conserver le fichier original, le PCM traité et les réglages du profil.
3. Lire le signal sur l’Apogee Duet 3 et enregistrer le retour sur ses entrées ligne. En parallèle, le retour numérique BlackHole permet de vérifier séparément ce que produit le lecteur.
4. Aligner les extraits, compenser le gain fixe de la boucle avec une prise neutre, puis comparer les courbes à la référence numérique. Répéter les prises et conserver les horodatages pour distinguer une variation de filtre d’un écart sur le trajet matériel.

![Deux comparaisons de formes d’onde. Sur le sinus, la cloche de +6 dB double presque l’amplitude. Sur le signal carré, le passe-bas arrondit les transitions. Le signal capté par la Duet se superpose au rendu numérique DSP.](../../../site/assets/audio/rew-dsp-waveforms-fr.png)

Ces extraits proviennent du canal gauche des prises à 48 kHz. Le bleu montre le fichier REW original, l’orange pointillé le PCM rendu par le DSP et le vert le retour analogique de la Duet. Le recalage temporel et la calibration compensent le trajet de mesure. L’effet du filtre sur l’amplitude reste visible.

## Résultats de la campagne

| Vérification | Résultat dans le banc |
| --- | --- |
| Réponse des filtres | 69 rendus numériques conformes sur 69, de 44,1 à 192 kHz. |
| Retour analogique | Écart maximal de 0,005 dB entre réponse analogique et numérique, rapportées au profil neutre, pour les corrections testées à 48 kHz sur 20 Hz–20 kHz. |
| Réactivité avec réserve de 500 ms | Sur la Duet à 96 kHz, délai médian de 509,3 → 49,4 ms pour l’EQ et de 557,0 → 59,7 ms pour le préampli. Le début est mesuré au premier 1 % d’un changement de niveau de 6 dB. |
| Lecture numérique neutre | 9 216 000 valeurs PCM 24 bits reproduites exactement à 96 kHz sur BlackHole et à gain unité. |
| Continuité de la Duet | Aucun saut de phase sur 15 prises à 96 kHz stabilisés. Les ouvertures directes après bascule 48 → 96 kHz reproduisent par intermittence le saut, y compris avec les utilitaires Apogee quittés. |

La comparaison nous a permis de rapprocher l’EQ et le préampli de la sortie tout en conservant la réserve de réception. Elle a aussi permis de raccourcir la préparation des longues réponses impulsionnelles et d’isoler un transitoire sur le trajet de la Duet. Les résultats s’appliquent au Mac, aux trajets et aux versions du moteur testés. La boucle analogique mesure l’interface et le chemin de conversion. Les mesures acoustiques d’une pièce ou d’enceintes demandent un protocole dédié.

Pour explorer les autres éléments du traitement, consulter [l’introduction au DSP](start.md) et [la continuité de lecture](continuity.md).
