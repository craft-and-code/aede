# history — Consulter l’historique

history affiche les écoutes de la plus récente à la plus ancienne, avec résumé/compteurs. play enregistre automatiquement ; played ajoute une écoute extérieure. La pagination règle l’affichage, pas les enregistrements mémorisés.

Les écoutes de titres enregistrées par Aède ou saisies manuellement apparaissent dans le même ordre chronologique que les scrobbles clients. Un scrobble est affiché comme une déclaration du client, sans durée ni état de fin de lecture.

Le résumé de la piste la plus écoutée s’appuie sur les compteurs conservés, même si les écoutes individuelles correspondantes ne figurent plus dans le journal.

--remove demande l’effacement de tout l’historique, pas seulement la page visible. --yes évite la confirmation. played TITRE --remove retire plutôt la dernière écoute d’une seule piste. Effacer l’historique ne supprime ni musique ni notes.

`--limit`, `--offset` et `--all` servent à consulter l’historique. Toute commande qui combine l’une de ces options avec `--remove` est refusée avant la confirmation ou l’effacement.

L’effacement inclut les visites radio, podcast et vidéo conservées, y compris après import, ainsi que les scrobbles clients du propriétaire courant. La confirmation et le bilan comptent les mêmes événements. Les totaux cumulés externes et les enregistrements qui évitent les doublons lors des nouvelles tentatives gardent leur durée de vie distincte.

La CLI actuelle n’exporte pas history en CSV/JSON/--output. Utiliser backup pour le préserver. Données personnelles dans user.json ; rules les exclut volontairement.

La lecture du magasin personnel et les imports personnels complets refusent les dates, durées et compteurs non nuls de type invalide ou hors de leur plage entière non signée, ainsi que les indicateurs de fin d’écoute qui ne sont pas booléens. Une preuve invalide ne peut donc pas devenir silencieusement une date à zéro, une durée ou un compteur nul, ou une écoute incomplète lors d’une sauvegarde ultérieure. Les valeurs zéro/faux par défaut des anciens champs absents ou nuls et la récupération des compteurs d’écoutes terminées restent compatibles.

Chaque écoute native ou compteur doit indiquer une référence de piste lisible et non vide. Une piste absente du catalogue actuel conserve une référence valide en attente de rattachement.

Le magasin personnel et ses imports acceptent un seul compteur par propriétaire et par piste. La présence d’un doublon entraîne un refus avant toute modification du magasin.

## Syntaxe et arguments

```text
aede history
```

Aucun argument positionnel.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--yes` | Accepter la confirmation demandée par cette commande. Vérifier l’opération auparavant ; réserver aux exécutions automatisées maîtrisées. |
| `--remove` | Effacer tout l’historique après confirmation, pas seulement la page visible. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede history --limit 20
aede history --offset 20 --limit 20
aede history --remove
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[played](played.md), [play](play.md), [backup](backup.md).

Guide détaillé existant : [annotating.md](../../annotating.md).
