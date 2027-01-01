# reset — Reconstruire le catalogue

Après avoir présenté le catalogue et demandé confirmation, `reset` supprime le catalogue JSON actif ou vide le catalogue SQLite actif en conservant SQLite comme format. La musique, les données personnelles, les sources et les conclusions conservées séparément subsistent.

Si un ancien catalogue contient encore ses conclusions, reset préserve ses verdicts, empreintes et analyses importées dans conclusions.json après confirmation et avant la suppression. Si cette sauvegarde échoue, le catalogue reste intact et reset signale une erreur.

Si le fichier de conclusions séparé est illisible, reset le signale et le laisse intact. La suppression est refusée quand le catalogue contient encore des conclusions intégrées.

Il faut nommer à nouveau les dossiers suivis lors de la reconstruction. La commande de scan affichée inclut le chemin absolu du dossier de données et les anciennes racines. La copier avant de fermer le terminal.

`reset` porte sur le catalogue entier. Un nom de dossier en argument est refusé, même avec `--yes`. Pour retirer un seul dossier, utiliser `aede roots --remove <dossier>`.

Si le catalogue, le format de stockage sélectionné ou un journal de récupération SQLite change pendant la confirmation, la commande s’arrête. Vérifier le catalogue actuel avant de recommencer. La commande refuse aussi les liens symboliques et, sous Unix, les liens physiques vers le catalogue ou ses fichiers auxiliaires SQLite.

Dans un shell POSIX, la commande affichée conserve littéralement les espaces, guillemets et signes dollar présents dans le dossier de données et les noms des racines.

Faire une sauvegarde auparavant pour récupérer exactement l’état du catalogue. --yes accepte la suppression sans question ; cela ne la rend pas réversible. Sans catalogue, reset indique qu’il n’y a rien à retirer.

## Syntaxe et arguments

```text
aede reset
```

Aucun argument positionnel.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--yes` | Accepter la confirmation demandée par cette commande. Vérifier l’opération auparavant ; réserver aux exécutions automatisées maîtrisées. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede backup before-reset.aede
aede reset
aede scan "$HOME/Music"
```

## Résultat et erreurs

Avant confirmation, le tableau indique pistes, albums, artistes, racines suivies et fichier de catalogue à supprimer. Après suppression, “catalog removed” est suivi d’un scan avec les anciennes racines pour reconstruire. Répondre non affiche “nothing was removed” et réussit sans suppression ; un catalogue absent réussit aussi avec explication. Un catalogue présent illisible ou une suppression impossible renvoie une erreur. Reconstruire exige des racines explicites et peut nécessiter de rétablir les exclusions ; restaurer une sauvegarde retrouve la configuration exacte.

## Pour continuer

[backup](backup.md), [scan](scan.md).

Guide détaillé existant : [library.md](../../library.md).
