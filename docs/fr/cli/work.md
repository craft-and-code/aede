# work — Explorer une œuvre

work ouvre une identité de composition et ses enregistrements. Compositeurs, paroliers, auteurs et arrangeurs sourcés restent distincts des interprètes d’un enregistrement. Les relations partie-d’œuvre explicites permettent navigation parent/mouvements.

Une œuvre présente seulement par récupération est identifiée comme preuve externe. Le partage d’un tag WORK ne crée pas d’identité commune canonique. query work:ID_PARENT sélectionne les parties identifiées ; les textes locaux restent cherchables sans inventer des relations.

Les pages d’œuvres locales ou seulement sourcées conservent la confiance et la décision propres à chaque déclaration. Accepter un rapprochement permet sa navigation ; cela ne remplace pas son score par une identification certaine.

Une relation partie-d’œuvre fiable s’applique aux interprétations locales portant le MBID exact de son œuvre enfant, y compris les rattachements sourcés fiables. Navigation vers le parent et recherche partagent cette portée ; l’enregistrement d’origine reste l’hôte de la preuve. Cela ne rapproche pas des œuvres homonymes, n’infère pas d’ascendance transitive et ne multiplie pas la relation conservée.

Quand les tags locaux et des sources fiables désignent le même identifiant d’œuvre, sa liste et les liens Continue réunissent leurs enregistrements, chacun affiché une seule fois. L’identifiant, le titre local, le titre d’une source fiable et le titre conservé dans une relation partie-d’œuvre ouvrent la même fiche. Deux titres identiques ne rapprochent pas des œuvres d’identifiants différents. Une proposition en attente, refusée ou conflictuelle reste une preuve et ne peut ajouter d’enregistrement sans acceptation explicite.

Une œuvre connue uniquement par les sources affiche aussi les mêmes enregistrements fiables sous chacun de ses titres mémorisés, y compris les traductions fournies pour différents enregistrements.

La CLI et l’API choisissent le même titre pour l’œuvre, ses parents et ses mouvements. Un titre local non vide et univoque prime, puis un titre lisible issu d’une preuve directe fiable, puis d’une relation parente fiable. L’identifiant de l’œuvre sert de libellé si aucun titre lisible n’est disponible.

Un crédit de composition reste visible comme preuve sourcée sans ajouter l’enregistrement qui porte l’observation. Si un ancien catalogue contient plusieurs lignes pour l’identifiant sélectionné, la CLI peut ouvrir une fiche à partir des sources fiables lorsqu’elles couvrent tous les enregistrements de ces lignes. Sinon, elle invite à relancer un scan, même si le titre recherché ne correspondait qu’à un seul doublon.

Supprimer le dernier crédit manuel de composition retire la fiche d’œuvre si ce crédit en était la seule preuve. Une relation partie-d’œuvre indépendante peut toujours alimenter la fiche.

Continue propose des commandes copiables vers les entités voisines. Ces pages n’ont ni CSV/JSON/M3U, pagination ou --output dans la CLI actuelle ; query/export fournissent sélections/graphe structurés.

## Syntaxe et arguments

```text
aede work <title|MusicBrainz ID>
```

Un titre ou identifiant MusicBrainz du bon type. Remplacer les exemples par ceux affichés.

## Options de cette commande

Cette commande n’a pas d’options spécifiques.

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede work MUSICBRAINZ_WORK_ID
aede query "work.mbid:=MUSICBRAINZ_WORK_ID"
```

Les valeurs ID en majuscules sont des exemples. Copier le vrai identifiant affiché ; ne pas saisir l’exemple ni des chevrons.

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[recording](recording.md), [query](query.md).

Guide détaillé existant : [commands.md](../../commands.md).
