# roots — Gérer les dossiers suivis

Sans argument, roots liste les dossiers suivis et exclus. Une racine est un dossier qu’Aède mémorise pour les prochains scans ; ce n’est pas le dossier de catalog.json. Retirer une racine laisse la musique sur disque.

La taille d’un dossier compte une fois par ligne chaque fichier audio conservé, y compris les fichiers sans piste au catalogue. Le nombre de pistes et la durée décrivent les pistes du catalogue. Le total général compte une seule fois les fichiers présents sous plusieurs dossiers suivis.

Utiliser roots --remove DOSSIER pour cesser son suivi, roots --exclude DOSSIER pour exclure un sous-dossier, et roots --exclude DOSSIER --remove pour annuler l’exclusion. La modification déclenche normalement un scan. --no-scan l’enregistre mais laisse le catalogue actuel visible jusqu’au prochain scan. Le retrait de la dernière racine vide le catalogue sans supprimer les annotations personnelles.

Si le scan automatique s’arrête avant l’enregistrement du catalogue, par exemple parce que le document personnel est illisible, les règles de suivi précédentes restent en vigueur. La même modification peut être relancée après correction de la cause.

La liste sans option n’ajoute aucun dossier. Pour en ajouter un, employer scan DOSSIER. Retirer un dossier non suivi ou annuler une exclusion inexistante produit une erreur.

La liste lit les chemins suivis et exclus indépendamment du fichier des conclusions. Une modification différée conserve à l’octet près le fichier des conclusions existant. Si les conclusions sont encore intégrées dans un ancien catalogue, Aède les transfère dans leur fichier séparé avant d’enregistrer les nouvelles règles.

Le retrait d’une racine et les changements d’exclusion identifient encore un dossier temporairement indisponible via un lien symbolique toujours présent, sans recréer sa cible. Une boucle de liens, un parent inconnu après un composant absent ou un fichier employé comme dossier est refusé avant enregistrement. Lors d’un retrait, le chemin enregistré exact est prioritaire. Si ce chemin est devenu un lien vers un dossier suivi ou exclu séparément, seule la règle nommée est retirée.

Pendant un scan, une entrée exclue reste ignorée si elle a été remplacée par un lien symbolique, y compris lorsque `--follow-symlinks` atteint son dossier parent par un alias.

Un dossier exclu avant sa création peut apparaître avec des majuscules différentes. Si le volume reconnaît les deux noms comme celui du même dossier, Aède applique l’exclusion au nom présent sur le disque. Sur un volume sensible à la casse, `Brouillons` et `brouillons` restent deux dossiers distincts.

Retirer l’exclusion d’un sous-dossier laisse les exclusions des dossiers parents en vigueur. La commande indique la règle parente qui couvre encore le chemin.

## Syntaxe et arguments

```text
aede roots [--no-scan] [--remove DOSSIER | --exclude DOSSIER [--remove]]
```

La consultation et la modification des exclusions refusent les chemins passés en plus. Un chemin vide est refusé avant toute modification.

Aucun argument pour la liste. Avec --remove seul, passer un seul chemin et le mettre entre guillemets s’il contient des espaces. --exclude prend son dossier en valeur. --no-scan exige l’une de ces modifications.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--remove` | Retirer la valeur personnelle désignée par cette commande ; sa portée est précisée ci-dessous. |
| `--exclude FOLDER_OR_ID` | Exclure le dossier indiqué (roots) ou le crédit provenant d’une source (credit), sans modifier l’audio. |
| `--no-scan` | Changer les dossiers suivis/exclus sans rescanner immédiatement. Exécuter scan ensuite pour actualiser le catalogue. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede roots
aede roots --exclude "$HOME/Music/Temporary"
aede roots --exclude "$HOME/Music/Temporary" --remove
aede roots --remove "/Volumes/Archive musicale" --no-scan
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[scan](scan.md).

Guide détaillé existant : [library.md](../../library.md).
