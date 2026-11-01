# DSP Premium : pistes futures

Cette page présente une proposition produit/recherche, **pas des commandes Premium disponibles ni un contrat de sortie validé**. Prix, droits, dates et périmètre final restent à décider. Les autres pages DSP décrivent les traitements présents, distincts de ces idées.

## Premières priorités envisagées

| Proposition | Possibilité | Travail préalable |
| --- | --- | --- |
| Profils automatiques par périphérique | Associer un profil enregistré à chaque casque/enceinte/sortie. | Identité du périphérique, association et politique de changement. Préréglages nommés partagés, import/export versionné et validation existent déjà. |
| Correction de pièce multiposition | Combiner plusieurs positions et dépasser la correction d’amplitude relative. | Agrégation des positions, conception phase/IR et validation acoustique. Import/capture d’amplitude d’une enceinte, calibration microphone facultative et aperçu/application PEQ guidés existent déjà. |

Le **Q** décrit la largeur d’un filtre paramétrique. Une **réponse impulsionnelle** décrit un filtre dans le temps ; la convolution l’applique à la musique. Ces filtres demandent des entrées mesurées/attribuées, pas une affirmation que toute courbe téléchargée améliore le son.

## Autres recherches

L’égalisation par modèle de casque dépend des mesures, licences et du placement. Égalisation paramétrique, convolution, crossfeed, protection true peak et fondu enchaîné DSP natif sont implémentés dans les [effets Phémios natif](effects.md) ; l’import/recherche AutoEq préparé et les préréglages partagés existent aussi. Leur présence ne fixe pas les droits Premium ; la CLI utilise le contrat de profil/préréglage partagé.

La compression nocturne pourrait réduire le contraste fort/calme dans certaines situations. Routage/gain/polarité/délai/EQ/IR des canaux source et sortie PCM native jusqu’au 7.1 sont implémentés dans les sources. Filtres de gestion des graves, correction multiposition et qualification matérielle/acoustique restent des travaux distincts.

Égalisation dynamique/compensation de volume, largeur mid/side, vitesse/hauteur et rendu binaural/spatial ajoutent des besoins perceptuels, de calcul et de données. Ce sont des candidats de recherche. Aucune option CLI/API actuelle ne les active. Le [transport PCM natif](../server/playback.md) existant réutilise le DSP actuel ; diffuser un futur effet par ce transport demanderait des réglages explicites et une validation. Le transport n’est pas un effet DSP Premium, et les transferts de fichiers originaux Subsonic n’appliquent pas de traitement serveur.

## Valider les évolutions

Conserver un bypass explicite et les fichiers/tags intacts. Mesurer réponse, stabilité, repliement, crêtes, périmètres de normalisation, jonctions et indépendance de taille des blocs. Afficher étapes/latence/profil réellement actifs. Préférences d’écoute et fidélité demandent une validation perceptuelle, pas seulement des courbes attrayantes. Jonctions matérielles et budgets NAS restent à tester même pour la base présente.

La [proposition DSP](../../design/dsp-product-proposal.md) rassemble recherche, priorités envisagées et sources. Elle servira aux mises à jour ; ses pourcentages sont des estimations de planification, pas des qualités mesurées ni garanties de disponibilité.
