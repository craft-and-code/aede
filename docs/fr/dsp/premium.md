# DSP Premium : pistes futures

Cette page présente une proposition produit/recherche, **pas des commandes Premium disponibles ni un contrat de sortie validé**. Prix, droits, dates et périmètre final restent à décider. Les autres pages DSP décrivent les traitements présents, distincts de ces idées.

## Premières priorités envisagées

| Proposition | Possibilité | Travail préalable |
| --- | --- | --- |
| Égaliseur paramétrique | Plusieurs filtres cloche/plateau/passe-haut/passe-bas, avec fréquence, gain, Q et bypass. | Stabilité, marge sûre, presets et changements progressifs sans clic. |
| Profils par périphérique | Réglages casque/enceintes/sortie séparés, import/export et profil actif lisible. | Validation, format/version et changements sûrs. |
| Correction de pièce guidée | Mesurer et préparer une correction depuis plusieurs positions. | Calibration du microphone, validation acoustique et parcours guidé ; le moteur FIR existant n’est qu’une composante. |

Le **Q** décrit la largeur d’un filtre paramétrique. Une **réponse impulsionnelle** décrit un filtre dans le temps ; la convolution l’applique à la musique. Ces filtres demandent des entrées mesurées/attribuées, pas une affirmation que toute courbe téléchargée améliore le son.

## Autres recherches

L’égalisation par modèle de casque dépend des mesures, licences et du placement. Convolution, crossfeed, protection true peak et fondu enchaîné DSP natif sont implémentés dans les [effets Phémios natif](effects.md) ; leur existence ne fixe pas les droits Premium et n’en fait pas des options CLI.

La compression nocturne pourrait réduire le contraste fort/calme dans certaines situations. Balance/niveaux/délais/polarité et gestion des graves demandent des sorties adaptées. La correction assistée de pièce exige microphone calibré, plusieurs positions et expertise acoustique ; elle n’est pas promise pour la première sortie.

Égalisation dynamique/compensation de volume, largeur mid/side, vitesse/hauteur et rendu binaural/spatial ajoutent des besoins perceptuels, de calcul et de données. Ce sont des candidats de recherche. Aucune option CLI/API actuelle ne les active. Le [transport PCM natif](../server/playback.md) existant réutilise le DSP actuel ; diffuser un futur effet par ce transport demanderait des réglages explicites et une validation. Le transport n’est pas un effet DSP Premium, et les transferts de fichiers originaux Subsonic n’appliquent pas de traitement serveur.

## Valider les évolutions

Conserver un bypass explicite et les fichiers/tags intacts. Mesurer réponse, stabilité, repliement, crêtes, périmètres de normalisation, jonctions et indépendance de taille des blocs. Afficher étapes/latence/profil réellement actifs. Préférences d’écoute et fidélité demandent une validation perceptuelle, pas seulement des courbes attrayantes. Jonctions matérielles et budgets NAS restent à tester même pour la base présente.

La [proposition DSP](../../design/dsp-product-proposal.md) rassemble recherche, priorités envisagées et sources. Elle servira aux mises à jour ; ses pourcentages sont des estimations de planification, pas des qualités mesurées ni garanties de disponibilité.
