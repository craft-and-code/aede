# rules — Partager ses décisions

rules liste les choix humains reproductibles, les exporte dans un fichier versionné ou fusionne ce fichier. Il inclut décisions de sources, sources manuelles, exclusions de crédits, règles de classement d’artistes, parutions manquantes mises de côté, requêtes enregistrées et annotations de relations.

C’est différent de backup : historique, notes/favoris/étoiles ordinaires des entités et biographies/images externes sont exclus. Exporter les notes séparément ou utiliser backup pour une photographie complète.

Les dates des décisions de classement d’artistes et des parutions mises de côté doivent être des entiers non signés lorsqu’elles sont renseignées. Les identifiants et titres de parutions, ainsi que les deux graphies d’une règle de classement, doivent être du texte lorsqu’ils sont renseignés. Les champs absents ou nuls gardent leur traitement historique.

Les dates de revue de source et d’exclusion de crédit suivent la même règle. Une date renseignée mais invalide entraîne le refus du fichier avant tout remplacement d’une décision locale. Une date absente ou nulle conserve sa valeur historique de zéro.

--export écrit dans le terminal ou --output FICHIER. --import FICHIER fusionne un document aede-rules compatible et compte les éléments ajoutés, actualisés, conservés et les collections importées (définitions nouvelles ou remplacées). Le bilan compte les fiches de source manuelles séparément des décisions de revue et des exclusions de crédits. Export/import sont incompatibles ; --output sans export est refusé. Garder une sauvegarde avant d’importer des décisions à annuler ensuite individuellement.

L’import applique les renommages admissibles d’après les identifiants stables, puis rapproche les autres collections par leur nom. Pour un même compte, un renommage peut prendre un nom libéré par un autre renommage accepté. Un nom qui reste occupé demeure réservé. Les mêmes règles s’appliquent aux collections dans `notes --import`.

Pour un même compte, l’import d’une parution mise de côté portant le même UUID MusicBrainz conserve la décision locale, quelle que soit la casse de l’UUID. Les anciens identifiants qui ne sont pas des UUID sont comparés littéralement. Cette règle vaut aussi pour `notes --import`.

L’import respecte aussi ce périmètre : un fichier contenant des écoutes, des annotations ordinaires d’entités, des préférences clientes, des listes ou un état de lecture, des preuves de déplacement de fichiers ou des données récupérées d’une source autre que `manual` est refusé. Utiliser notes, sources ou backup pour ces documents. Les deux magasins sont écrits et synchronisés dans des fichiers temporaires avant le premier remplacement. Un refus de destination ou une erreur pendant cette préparation préserve les deux magasins existants. Les deux remplacements finaux restent indépendants.

L’entrée doit désigner un fichier JSON local ordinaire. Dossiers, périphériques et tubes nommés sont refusés avant ouverture, pour éviter d’attendre indéfiniment l’écrivain d’un tube. Les liens symboliques vers des fichiers ordinaires restent acceptés ; un fichier absent reste une erreur et aucun mode de lecture depuis stdin n’est ajouté.

Si le fichier change ou devient indisponible pendant la lecture, l’import s’arrête avant la fusion.

Les clés JSON répétées sont refusées à tous les niveaux avant la fusion.

Le résumé ne prend aucun verrou d’écriture. L’export le conserve pour obtenir un état cohérent des deux fichiers de décisions ; l’import le conserve pendant la fusion.

## Syntaxe et arguments

```text
aede rules
```

Aucun argument positionnel ; --import fournit son fichier.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--export` | Exporter le document mémorisé propre à cette commande. Ce n’est pas le même résultat qu’une liste affichée en CSV/JSON. |
| `--import FILE` | Fusionner un document exporté depuis FICHIER ; consulter les règles de conflit précisées ci-dessous. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede rules
aede rules --export --output rules.json
aede rules --import rules.json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[backup](backup.md), [notes](notes.md), [review](review.md).

Guide détaillé existant : [commands.md](../../commands.md).
