# credits — Auditer les crédits

credits audite hors ligne la couverture des crédits MusicBrainz d’enregistrement/œuvre et d’édition exacte. Sans sélection, les comptes sont regroupés par album. Un titre, un identifiant MusicBrainz, une référence d’édition locale ou un dossier donne le détail des enregistrements et des fichiers représentatifs. Une identité ou un dossier exact prime sur un titre ressemblant. Les comptes d’enregistrement portent sur les enregistrements canoniques, pas chaque fichier dupliqué. Les comptes d’édition portent sur les sorties locales : deux éditions partageant les mêmes enregistrements restent distinctes.

credited signifie crédits utilisables ; empty, recherche terminée sans crédit ; waiting, recherche à faire ; untrusted, preuve présente non admissible ; unidentified, identité d’enregistrement insuffisante. Ces états distinguent absence de crédits et absence de recherche. Crédits d’enregistrement et d’œuvre sont séparés.

Les recherches d’enregistrement et d’édition exigent un UUID MusicBrainz valide. Un identifiant local absent ou malformé donne l’état `unidentified`, et non `waiting`, sans déclencher de demande de crédits. La couverture d’édition exige aussi une réponse terminée et approuvée pour cette édition exacte. Une identité de groupe de sorties ou une interrogation d’enregistrement ne termine pas celle de l’édition. Les crédits manuels d’édition sont comptés séparément : ils ne prétendent pas que MusicBrainz a été interrogé.

Pour un enregistrement ou une édition en attente, copier la commande `fetch --credits --credit-ref` affichée. Elle cible l’édition locale et ses enregistrements, même si d’autres éditions partagent le dossier. Pour répéter une réponse terminée, utiliser `fetch --full`. L’option `credits --json` conserve les champs d’enregistrement et ajoute la couverture d’édition sans demande réseau.

Une réponse MusicBrainz terminée pour les crédits d’un enregistrement est réutilisée pour toutes ses présences locales, y compris lors d’une récupération limitée au dossier d’une autre édition. La décision de revue reste indépendante : une preuve en attente ou rejetée ne devient pas fiable par réutilisation du cache, et `fetch --credits --full` redemande explicitement. Une réponse absente ou incomplète reste récupérable. Les interrogations d’édition restent distinctes.

La couverture d’enregistrement reconnaît le UUID exact du tag et les alias confirmés par la recherche terminée. Accepter une preuve liée à un autre enregistrement la rend visible dans la navigation, tandis que l’UUID local reste à interroger.

## Syntaxe et arguments

```text
aede credits [album title|MusicBrainz ID|release reference|folder] [--json]
```

Une recherche de titre composée uniquement de ponctuation cherche ces caractères littéralement.

Titre d’album, identifiant MusicBrainz de parution ou dossier existant facultatifs.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede credits
aede credits "Kind of Blue"
aede credits "$HOME/Music/Jazz" --json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[fetch](fetch.md), [credit](credit.md), [recording](recording.md), [work](work.md).

Guide détaillé existant : [commands.md](../../commands.md).
