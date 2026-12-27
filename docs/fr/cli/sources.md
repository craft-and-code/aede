# sources — Comprendre les preuves externes

sources conserve une seconde couche de propositions attribuées à côté des tags. Le résumé compte par source les observations rattachées ou en attente, les revues et les exclusions de crédits. --list affiche les observations avec leur confiance et leur rattachement, ainsi que les décisions conservées même si l’observation associée est absente. --source filtre les observations et les décisions. Avant le premier scan, les observations importées apparaissent en attente. La consultation du catalogue est indépendante du magasin d’analyses audio.

La liste signale les crédits, les images et la présence de biographies, sans afficher d’extrait de texte privé de son attribution. Les fiches montrent les biographies complètes avec leur source et leur licence, ainsi que les adresses d’images et les crédits conservés même sans métadonnées descriptives. Une réponse vide terminée reste distincte d’une source jamais interrogée.

--export écrit le document de sources, y compris les décisions de revue et les exclusions de crédits lorsqu’aucune preuve récupérée ne reste ; --import fusionne un document du même format. --template crée des entrées vides munies de clés, éventuellement limitées à un nom en argument, pour une saisie manuelle précise. Choisir une seule opération : list, export, import, template ou forget. --output sert avec export/template. --source filtre list/forget ou nomme la source du modèle ; il est refusé avec le résumé, l’export ou l’import, qui concernent toutes les sources.

L’inventaire compte les profils Discogs conservés en attente d’actualisation. La liste signale ces lignes sans afficher les informations périmées du profil. L’export réimportable conserve ces observations, comme l’export de sources du serveur. Les fiches et les exports du graphe gardent leurs règles de fraîcheur.

Le modèle lit le catalogue structurel indépendamment du fichier d’analyses audio. Son filtre respecte les noms composés uniquement de signes de ponctuation. L’import ignore les lignes laissées vides et préserve les observations et revues existantes. Une réponse vide du fournisseur reste importable si son identifiant ou ses données de complétion attestent qu’une recherche a eu lieu. Le bilan d’import compte les décisions séparément des observations.

L’import valide tout le document avant la fusion. Chaque ligne doit donner une référence d’entité lisible et les marqueurs de relations complètes doivent être des booléens. Une preuve d’enregistrement ou d’édition marquée complète doit contenir des crédits, œuvres, œuvres parentes et attributs lisibles ; une collection imbriquée mal formée est refusée sans modifier les sources existantes, le catalogue, les données personnelles ou les fichiers audio. Une réponse complète vide reste valable et les anciennes preuves incomplètes conservent leurs règles de compatibilité. Voir le [format des sources](../../design/attribution.md).

Le chemin d’import doit désigner un fichier JSON local ordinaire. Dossiers, périphériques et tubes nommés sont refusés avant ouverture ; un lien symbolique vers un fichier ordinaire reste accepté. Un refus préserve les magasins existants et libère le verrou d’écriture.

L’import vérifie l’identité et la taille du fichier autour de la lecture. Un remplacement, une troncature ou une disparition détectés arrêtent l’opération avant la fusion des sources.

Les documents de sources enregistrés ou importés refusent les clés JSON répétées, y compris dans les objets imbriqués, ainsi que plusieurs exclusions pour la même relation exacte dans un même document.

--forget retire les preuves et leurs décisions de revue/exclusion dans la portée choisie, y compris les décisions conservées sans preuve en cache. Les preuves et décisions supprimées sont comptées séparément ; aucun tag ni fichier musical ne change. Aucun nom positionnel sauf avec --template NOM : ouvrir album/artist/track pour consulter une entité. review accepte une proposition, credit corrige un crédit précis, backup sauvegarde tout.

Le résumé, la liste, l’export et le modèle lisent les données sans prendre de verrou d’écriture. Import et forget conservent ce verrou pendant les modifications.

## Syntaxe et arguments

```text
aede sources
```

Aucun argument positionnel sauf un nom facultatif avec --template.

## Options de cette commande

Le retrait exige une confirmation même s’il ne reste que des décisions de revue/exclusion sans preuve en cache. Le récapitulatif indique le répertoire effectif, la source et les nombres distincts d’enregistrements, de revues et d’exclusions de crédits. Une récupération réseau ne reconstitue pas les décisions personnelles ni les données de sources saisies manuellement. Une annulation préserve les données ; un magasin vide ne demande aucune confirmation ni réécriture. Voir la [migration des scripts](options.md#forgetting-data-and-migrating-scripts).

| Option | Effet |
| --- | --- |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--forget` | Retirer les données/décisions mémorisées dans cette portée. Aucun fichier audio n’est supprimé ni retagué. |
| `--yes` | Confirmer le retrait avec `--forget` sans question. Nécessaire pour un retrait automatisé ; refusé sans `--forget`. |
| `--list` | Lister les enregistrements ou décisions mémorisés au lieu du résumé/de l’opération habituelle. |
| `--source NAME` | Filtrer --list/--forget ou choisir la source de --template. Refusé avec le résumé, l’export ou l’import. |
| `--export` | Exporter le document mémorisé propre à cette commande. Ce n’est pas le même résultat qu’une liste affichée en CSV/JSON. |
| `--template` | Créer un document de sources manuelles vide pour les entités, éventuellement limité au nom fourni en argument. |
| `--import FILE` | Fusionner un document exporté depuis FICHIER ; consulter les règles de conflit précisées ci-dessous. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede sources
aede sources --list --source musicbrainz
aede sources --export --output sources.json
aede sources --template "Miles Davis" --output manual-sources.json
aede sources --import manual-sources.json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[fetch](fetch.md), [review](review.md), [credit](credit.md), [backup](backup.md).

Guide détaillé existant : [sources.md](../../sources.md).
