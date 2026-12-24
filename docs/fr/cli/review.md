# review — Examiner les identités proposées

review liste correspondances de noms incertaines et conflits entre identités de sources et tags. Chaque proposition possède un identifiant stable. Comparer les faits avant d’accepter : cela autorise précisément cette preuve dans navigation et requêtes ; un refus la garde seulement comme preuve.

La liste normale montre les cas en attente. --all inclut les décisions résolues. --interactive présente les cartes contextuelles dans le terminal. --accept ID, --reject ID et --undo ID sont des actions distinctes qui refusent le filtre de nom, la pagination, le filtre de source et le mode interactif. --undo retire la décision explicite. Une proposition approximative ou en conflit revient en attente. Une proposition qui figurait dans la liste uniquement à cause de sa décision quitte la revue.

Aucun tag n’est réécrit. Confiance de source et décision personnelle restent séparées : accepter ne crée pas un identifiant lu dans l’audio. Les décisions restent dans sources.json et passent par rules export/import. Les identifiants invalides, ambigus ou absents sont refusés. doctor aide à trouver les cas à traiter.

Un UUID MusicBrainz valide désigne la même preuve en majuscules ou minuscules. Sa décision survit à un rafraîchissement qui change seulement la casse et reste applicable à la revue et à son annulation. Cela couvre aussi les réponses AcoustID/Fanart identifiées par MBID et le suffixe UUID d’une URL d’index construite pour Cover Art Archive, en conservant son espace édition/groupe. L’import refuse les décisions en double pour ces identifiants équivalents ; les autres sélecteurs de fournisseurs, URL arbitraires et anciens identifiants qui ne sont pas des UUID restent littéraux. Les refus conservés restent applicables même avant l’existence de la réponse en cache correspondante.

Remplacer une proposition retire seulement sa propre décision devenue obsolète. Les choix conservés pour d’autres identités restent valables : une nouvelle proposition déjà refusée reste refusée. Une redirection MusicBrainz vérifiée transmet la décision de son alias uniquement si l’identité canonique n’a pas déjà sa propre décision explicite. Une décision importée explicitement peut toujours remplacer le choix correspondant exactement.

Les cartes et messages de décision affichent noms, faits, chemins et adresses importés littéralement, sans exécuter de caractères de contrôle du terminal. La pagination est vérifiée même si aucune proposition n’attend une décision.

Les liens d’album MusicBrainz utilisent l’identité du groupe de parutions conservée. Si une réponse sans groupe garde explicitement son identifiant d’édition, le lien ouvre cette édition. La carte compare la proposition à l’identifiant local de la même catégorie. Un filtre composé uniquement de signes de ponctuation recherche ces signes littéralement.

Les propositions AcoustID ouvrent l’identifiant d’interprétation MusicBrainz conservé lors de la recherche. Aucun identifiant de page de piste AcoustID n’est déduit : cet identifiant n’est pas conservé dans cette preuve.

La revue lit le catalogue structurel et les sources conservées indépendamment du fichier de résultats d’analyse audio. Lire la liste ne prend aucun verrou d’écriture. La revue interactive et les décisions directes conservent ce verrou pendant l’enregistrement des choix.

## Syntaxe et arguments

```text
aede review [name] [--interactive] | aede review --accept=<ID> | --reject=<ID> | --undo=<ID>
```

Filtre de nom facultatif pour la liste seulement ; décisions directes avec les identifiants affichés. Remplacer CLAIM_ID.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--source NAME` | Filtrer selon le nom de source/d’outil mémorisé. Employer les noms affichés dans la liste correspondante. |
| `--accept ID` | Accepter précisément cette proposition pour la navigation et les requêtes, en conservant sa preuve de source. |
| `--reject ID` | Conserver la proposition comme preuve mais empêcher son usage comme relation de confiance dans navigation/requêtes. |
| `--undo ID` | Annuler cette décision (review) ou restaurer ce crédit de source exclu (credit). |
| `--interactive` | Examiner chaque proposition avec son contexte dans le terminal. Incompatible avec --accept, --reject et --undo. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Inclure décisions résolues et propositions en attente, sans limite de lignes. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede review
aede review --interactive
aede review --accept CLAIM_ID
aede review --undo CLAIM_ID
aede review --all
```

Les valeurs ID en majuscules sont des exemples. Copier le vrai identifiant affiché ; ne pas saisir l’exemple ni des chevrons.

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[sources](sources.md), [doctor](doctor.md), [rules](rules.md).

Guide détaillé existant : [sources.md](../../sources.md).
