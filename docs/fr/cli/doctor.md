# doctor — Diagnostiquer la bibliothèque

doctor signale les problèmes sans correction automatique : tags manquants, doublons, albums incomplets, identités de sources non résolues, crédits incomplets, informations obsolètes ou orphelines et désaccords entre sources. Les niveaux sont error, warning et info.

Une erreur désigne un fichier qui risque de ne pas se lire comme prévu : dommage, divergence MD5 ou durée illisible. Un titre, un artiste ou un album manquant est un avertissement. Pour les chapitres d’un SACD ou d’un Blu-ray et pour les fichiers vidéo, c’est une simple information, car ces sources contiennent rarement ces tags. Les formats hétérogènes et les pistes présentes sur plusieurs éditions sont aussi des informations.

Lire la raison et la commande proposée. Un doublon ou une suggestion de fusion ne supprime rien et ne fusionne personne. Un manque de crédits peut correspondre à un enregistrement non identifié ou à une recherche en attente ; `aede credits` les distingue avant de relancer le réseau. Accepter une proposition externe d’enregistrement ne fournit pas l’identifiant local valide exigé par `fetch --credits`.

--severity cible un niveau ; --all montre le rapport complet. --json conserve sa structure. doctor utilise le catalogue et les preuves mémorisées ; il n’interroge aucun fournisseur et ne vérifie pas tous les octets audio.

Le rapport du terminal indique sur deux lignes distinctes les fichiers sans verdict enregistré et ceux sans somme de contrôle prise en charge. `aede check` peut établir un verdict pour les premiers si leur format fournit une somme de contrôle prise en charge.

Pour suggérer un rapprochement sur la base d’initiales, le rapport exige le même dernier mot et une graphie qui abrège les prénoms de l’autre, comme `O. Osbourne` et `Ozzy Osbourne`. Un prénom absent ne suggère aucun rapprochement quand un crédit réunit plusieurs personnes, comme `Bob & Alice Smith`.

Le type d’une édition est comparé aux tags de ses pistes, y compris les pistes sélectionnées dans une image de disque. En cas de désaccord, le rapport indique le fichier qui fournit le tag. Un label indiqué par une source peut correspondre à n’importe quel nom complet de label de l’édition. Les dates sont comparées à leur précision commune. Ainsi, `1959-08` concorde avec `1959-08-17`.

Les comparaisons de sources utilisent l’orthographe littérale des valeurs composées uniquement de signes ou de ponctuation. Une valeur absente ne permet pas de conclure.

Quand deux fournisseurs de confiance décrivent le même artiste, un alias MusicBrainz non ambigu est rattaché à l’artiste local. Les dates de début et de fin sont comparées à leur précision commune. Les noms crédités sur une piste sont comparés en entier. Ainsi, `AC/DC` et `AC` sont deux crédits distincts.

Pour chaque fichier et chaque outil, `doctor` utilise le rapport MD5 le plus récent qui s’applique au fichier actuel. Une divergence MD5 dans ce rapport est signalée comme une erreur, même si le contrôle des trames FLAC a réussi.

Les annotations personnelles de relation en attente sont signalées uniquement pour le propriétaire local du CLI. Celles d’un autre compte ne contribuent ni aux détails ni aux compteurs ; la lecture du rapport ne modifie les données enregistrées d’aucun compte.

Une suggestion de doublon fondée sur les tags exige artiste, titre et durée positive lisible. Toutes les durées d’un groupe restent à trois secondes au plus de la plus courte ; des versions différentes ne sont pas réunies par une chaîne de durées intermédiaires. Cela reste une suggestion à examiner. Les pistes/disques manquants affichent les douze premières positions puis des points de suspension, même si un total erroné annonce des milliards de positions.

Les suggestions de doublons comparent l’ensemble des artistes crédités. Le tag `ARTISTS` est prioritaire sur `ARTIST`. L’ordre des noms ne change pas le groupe. Les pistes répétées sur le même ensemble d’éditions forment un seul diagnostic, qui nomme ces éditions et compte les pistes.

Le diagnostic d’artiste manquant utilise les mêmes règles que les crédits du catalogue. Un tag qui ne contient que des séparateurs ne fournit aucun nom. Si `ARTISTS` ne fournit aucun nom utilisable, `ARTIST` peut prendre le relais.

À titre et artistes crédités identiques, les UUID d’enregistrement MusicBrainz valides et distincts forment des groupes de doublons séparés. En cas de conflit, les pistes sans UUID valide sont examinées ensemble dans leur propre groupe. Pour estimer l’espace récupérable, `doctor` conserve le fichier complet le plus volumineux et additionne les autres fichiers complets distincts. Les pistes contenues dans une image commune ne contribuent pas à cette estimation.

Les suggestions de doublons et d’éditions alternatives exigent le même statut de compilation. Deux UUID valides et distincts de groupe de parutions, ou d’enregistrement pour deux pistes correspondantes, empêchent le rapprochement des albums même si leurs titres et leurs durées concordent.

Sans UUID d’enregistrement commun, deux pistes correspondantes dont les crédits principaux connus ne citent aucun interprète en commun bloquent aussi le rapprochement des albums. Si l’une des listes de crédits est absente, les autres critères s’appliquent.

La comparaison des listes de pistes distingue une piste explicitement numérotée 0 d’une piste sans numéro. La comparaison des encodages ignore la casse et les espaces autour du nom du codec. Une fréquence d’échantillonnage, une profondeur en bits, un nombre de canaux ou un débit à zéro est traité comme une valeur inconnue. Les différences d’encodage réelles peuvent toujours distinguer des éditions alternatives.

Des empreintes Chromaprint identiques indiquent une similitude acoustique. La comparaison utilise les empreintes non vides qui ont une durée enregistrée positive. Vérifiez l’égalité des fichiers ou du PCM décodé avant de supprimer une copie. Le champ JSON `type` de ce diagnostic garde sa valeur historique, `the same audio`.

Pour les images SACD, les diagnostics de titre manquant et de doublon utilisent le titre de la piste dans la table mémorisée. Une piste sans titre est signalée même quand le disque porte un titre.

Pour les pistes APE indexées à partir d’un fichier CUE, `doctor` signale les titres de piste manquants. Seuls les titres renseignés dans le fichier CUE servent à suggérer des doublons de pistes d’après leur titre.

Le diagnostic d’album manquant concerne les pistes extérieures à une édition du catalogue. Un SACD sans titre indexé sous son nom de fichier appartient à une édition. Le diagnostic de numéro de piste manquant concerne les pistes rattachées à une édition, dont l’ordre de lecture s’appuie sur ces numéros.

Le diagnostic de durée illisible concerne les durées inconnues. Une durée connue et enregistrée à 0 ms peut correspondre à un signal de moins d’une milliseconde.

Une position de disque absente ou nulle est rattachée au disque 1 pour rechercher les pistes et disques manquants, y compris entre dossiers apparentés. Mélanger des tags absents, à zéro et explicitement à un ne crée pas un disque distinct et ne sépare pas une même suite de pistes. Les positions positives et les totaux annoncés gardent leurs contrôles ; les tags originaux ne sont pas réécrits.

Une piste sans numéro connu peut occuper une position libre sur son disque. Toute piste peut fournir le total déclaré. Quand des pistes manquent malgré ces positions incertaines, `doctor` indique le nombre minimum de pistes manquantes. L’avertissement cite les fichiers sources du disque concerné.

Quand un fichier comporte plusieurs totaux de pistes ou de disques, `doctor` utilise le plus grand total lisible, y compris celui d’un numéro écrit sous la forme `1/12`. Si un disque présent porte un numéro supérieur au total déclaré, l’avertissement omet ce total et signale quand même les positions manquantes.

Le diagnostic de disque manquant peut rapprocher des dossiers portant le même UUID d’édition MusicBrainz valide même si leurs titres ou crédits d’artistes diffèrent. La casse de l’UUID est ignorée. Si un identifiant est absent ou mal formé, le rapprochement exige le même titre et le même artiste d’album connu. Deux UUID de groupes de parutions valides et distincts empêchent ce rapprochement et les suggestions de doublons ou d’éditions alternatives, même si les UUID figurent uniquement dans les groupes de parutions du catalogue. Les titres composés uniquement de signes sont comparés tels quels. Le diagnostic consulte le catalogue et les métadonnées mémorisées.

Pour les morceaux d’une image, la complétude des albums utilise les totaux de pistes/disques et la présence de pochette intégrée de chaque membre. La numérotation ou la pochette du conteneur ne se transmet pas à un autre album interne. Les sélections CUE conservent les totaux annoncés par leur source APE partagée. Ces contrôles décrivent les métadonnées mémorisées ; extraction et transmission des pochettes suivent leurs propres profils pris en charge.

Une édition compte comme illustrée si elle possède une pochette intégrée ou un chemin de pochette renseigné et dépourvu de caractère nul.

Les avertissements de qualité hétérogène comparent les noms des codecs identifiés en ignorant la casse et les espaces autour du nom. Ils comparent séparément les fréquences strictement positives. Ils utilisent les caractéristiques des morceaux sélectionnés, y compris ceux contenus dans une image. Une image ISO peut contenir des morceaux de formats différents. Les diagnostics d’album incomplet, de qualité hétérogène et de doublons de pistes citent chaque fichier source une seule fois par constat, même quand plusieurs pistes y font référence. Le diagnostic est recalculé depuis les métadonnées du catalogue à chaque exécution de `doctor`.

## Syntaxe et arguments

```text
aede doctor
```

Aucun argument positionnel.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--limit N` | Afficher au plus N détails ; entier strictement positif. Par défaut : 25, en affichage humain comme en JSON. Le bilan humain compte tous les problèmes filtrés. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le tableau des diagnostics filtrés par niveau et paginés. `--all` demande tout ; une page au-delà de la fin donne `[]`. |
| `--severity error\|warning\|info` | Conserver seulement les diagnostics error, warning ou info. Cela filtre le rapport, sans rien corriger. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede doctor
aede doctor --severity warning --all
aede doctor --json
```

## Résultat et erreurs

L’affichage humain compte tous les problèmes filtrés par niveau, les regroupe par type puis présente la page de détails demandée. Les caractères de contrôle des métadonnées et chemins sont affichés littéralement ; le JSON conserve leurs valeurs originales. La pagination et le niveau de sévérité sont validés avant la lecture du catalogue. Lire les raisons des diagnostics ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[credits](credits.md), [review](review.md), [check](check.md), [merge](merge.md).

Guide détaillé existant : [library.md](../../library.md).
