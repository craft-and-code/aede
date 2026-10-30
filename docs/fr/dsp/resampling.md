# Adapter la fréquence au périphérique

La **fréquence d’échantillonnage** est le nombre de trames PCM par seconde, par exemple 44100 Hz (44,1 kHz). Ce n’est ni le débit du fichier ni la profondeur entière du DAC. La changer demande de reconstruire/filtrer le signal puis de le rééchantillonner ; retirer ou répéter des échantillons produirait des erreurs.

## Choix natif automatique

Le lecteur natif choisit format, canaux et fréquence compatibles. Sans effets privilégie la fréquence source avant le format ; si elle n’est pas prise en charge, une adaptation peut encore être choisie et signalée. DSP conserve la priorité au flottant avant la distance de fréquence. Bit-perfect strict n’autorise que la fréquence originale et refuse une route incompatible au lieu de rééchantillonner. Consultez mode et fréquences source/sortie affichés ; un fichier 96 kHz ne signifie pas qu’une sortie ordinaire reçoit 96 kHz.

```sh
aede play /chemin/vers/morceau-96k.flac
```

Aucun sélecteur de fréquence de sortie n’existe actuellement en CLI. À fréquence identique, Aède contourne son convertisseur. Sinon, le décodage utilise une conversion à **bande limitée** avec état, avant gain/tonalité/protection. Le secours ffplay reçoit la fréquence décodée ; une conversion ultérieure de ffplay/système échappe aux diagnostics du convertisseur Aède.

<div id="dsd-distinguish-three-clocks" data-legacy-anchor></div>

## DSD : trois fréquences à distinguer

| Fréquence | Ce qu’elle représente |
| --- | --- |
| Fréquence DSD d’origine | Le rythme des bits du fichier, par exemple DSD64 à 2,8224 MHz. Il reste une propriété de la source. |
| Profil de conversion en PCM | 88,2 kHz par défaut, ou 176,4/352,8 kHz au choix. Les trois profils partent du DSD d’origine et conservent le même filtre d’écoute à 30 kHz. |
| Fréquence de sortie | Celle négociée avec le périphérique. Une conversion supplémentaire peut être nécessaire ; le profil DSD ne force pas le DAC à cette fréquence. |

```sh
aede play /chemin/vers/morceau.dsf --dsd-pcm-rate 176400
```

Ce réglage est indépendant du mode DSP et ne rééchantillonne pas les fichiers PCM ordinaires : leurs mesures de normalisation et de crête restent utilisables. Phémios le propose dans Réglages → Lecture → Conversion DSD vers PCM, pour les prochains titres préparés. Le profil d’analyse large bande reste distinct ; DoP transporte les bits DSD sans cette conversion.

À filtre identique, sélectionner davantage de trames PCM ne rétablit pas de nouvelles fréquences musicales. Le coût de traitement et la conversion finale dépendent du périphérique ; une valeur supérieure ne garantit pas un meilleur son. Voir [formats](formats.md) et [réglages natifs](effects.md).

## Pourquoi filtrer

Nyquist vaut la moitié de la fréquence. Au-delà du nouveau Nyquist, le signal ne peut plus être représenté et peut se replier en fréquences basses fausses (**aliasing**). Une baisse de fréquence filtre donc les aigus avant conversion. Une hausse ajoute des positions d’échantillons ; elle ne restaure pas de détails absents ni ne transforme une compression avec pertes en sans pertes.

Aède utilise la conversion FFT Rubato pour les couples fixes habituels et sinc pour les rapports inhabituels. L’état survit aux blocs. Le retard initial du filtre est retiré ; sa fin est vidée au terme d’un flux ininterrompu. Les pistes compatibles partagent état et limites cumulatives de trames, sans arrondi/réinitialisation indépendant à chaque fichier. Sauts et formats incompatibles abandonnent l’état en attente.

## Validation et limites

Les tests logiciels couvrent une grille documentée de fréquences/signaux : erreur de bande passante au plus 0,1 dB jusqu’à 80 % du Nyquist inférieur, rejet résiduel/repliement au moins 80 dB et retard de phase résiduel au plus une trame. La transition haute au-delà de cette bande est examinée séparément. Ce sont des résultats de tests, pas une promesse pour chaque signal, DAC, latence ou processeur NAS. La [revue DSP](../../coding/dsp-review.md#reference-signal-validation) détaille périmètre et limites.

L’exemple interactif montre positions d’échantillons et besoin de filtrage, sans mesurer les performances du convertisseur Rust. Buffers/transitions physiques restent à mesurer sur matériel ; voir [Continuité](continuity.md).
