# Mono, stéréo et multicanal

Un **canal** est un signal destiné à une position de haut-parleur. Leur nombre ne dit pas lequel est avant-gauche, centre ou arrière-droit. Aède conserve un masque/agencement connu lorsque le décodeur le fournit et refuse d’inventer les positions d’un multicanal non pris en charge.

## Mélange de lecture local

Mono/stéréo conservent leur sens ordinaire. Les routes CLI ordinaires sans effets et DSP ramènent les sources multicanales connues en stéréo avant protection de sortie. Le rendu natif partagé utilisé par Phémios et FlacCompagnon peut conserver les dispositions classiques jusqu’à huit canaux (7.1), avec repli stéréo/mono si aucune configuration compatible du périphérique n’est disponible. Le profil bit-perfect strict initial accepte uniquement mono/stéréo et refuse le multicanal au lieu de le mélanger. Les masques classiques de downmix couvrent 2.1, 3.0, 3.1, quad, 4.0, 5.0, 5.1, 7.0 et 7.1. Un nombre connu avec masque inconnu reste refusé.

Le **downmix** combine les canaux au lieu de supprimer tout sauf gauche/droite. Le centre contribue aux deux côtés ; les ambiances à leur côté. Les coefficients habituels centre/ambiance sont −3 dB (environ 0,707), inspirés d’ITU-R BS.775. En 7.1, côtés/arrière utilisent chacun −6 dB avant réduction finale. Chaque ligne stéréo est réduite prudemment pour qu’une somme de signaux cohérents à pleine échelle ne sature pas.

Exemple 5.1 : gauche reçoit avant-gauche + 0,707 centre + 0,707 ambiance-gauche, puis le coefficient prudent final ; droite fonctionne de même. La matrice réelle dépend du masque connu. Le niveau global peut diminuer en conservant le contenu de ces canaux. Ce n’est pas une recette universelle de mixage cinéma.

## Le LFE est omis

Le canal `.1` est celui des **effets basse fréquence**, pas toutes les basses de la musique. Aède l’omet dans le mélange stéréo actuel. Les basses présentes dans les canaux principaux restent. La gestion des graves et la coupure de caisson restent à développer. Les profils partagés proposent déjà routage, gain/polarité, délai fractionnaire, EQ et IR mono par canal source avant placement des enceintes ou réduction stéréo. Sur une route native multicanale, le LFE conserve sa position ; son omission concerne le downmix stéréo par défaut.

```sh
aede play /chemin/vers/fichier-5.1-reconnu.flac --normalize off
```

Pas d’option downmix nécessaire : le lecteur local choisit ce parcours stéréo. Désactiver la normalisation ne désactive pas le mélange. Un agencement inconnu/non accepté produit une erreur explicite plutôt qu’une position devinée.

## Limites de décodage et sortie

Le décodage de secours FFmpeg ne fournit actuellement pas de masque fiable au-delà de la stéréo : ce multicanal ne peut pas être mélangé par Aède ; mono/stéréo restent possibles. Format/agencement source sont conservés pour les diagnostics malgré une lecture stéréo. La [route PCM native](../server/playback.md) conserve la stéréo par défaut. Une demande explicite `native_channels: true` à la fréquence source peut conserver jusqu’à huit canaux, confirmés par le masque retourné. Ce transport PCM flottant ne garantit pas la restitution bit à bit des entiers originaux. [Subsonic/OpenSubsonic](../server/subsonic.md) transfère le fichier encodé original : son client gère le décodage et le mélange des canaux.

La matrice n’ajoute pas de latence de traitement et n’alloue rien par bloc ; les buffers système/périphérique sont une autre question. Le modèle interactif illustre canaux connus et LFE omis, sans détecter vos enceintes ni transmettre de multicanal.

Voir [Choix de sortie](output.md) et [futures idées de canaux/gestion des graves](premium.md).

Pour l’ALAC multicanal uniquement, `--assume-alac-layout` et les Réglages de lecture de Phémios permettent de supposer l’ordre Apple si la déclaration manque. Le défaut reste strict et les contradictions restent des erreurs. Ce choix explicite de décodage ne détecte pas les haut-parleurs. Les [formats](formats.md) précisent les dispositions prises en charge.

Le [contrat de sortie multicanale partagée](../../design/room-correction.md#native-speaker-output-up-to-71) décrit la négociation, les effets réservés à la stéréo, les transitions de disposition et la qualification matérielle restante.
