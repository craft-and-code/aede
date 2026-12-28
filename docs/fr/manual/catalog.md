# Catalogue et sécurité des données

Aède catalogue la musique locale. Sa [collection physique](../server/personal.md#physical-collection), privée par compte, conserve exemplaires, acquisitions et prêts via l’API et Phémios, indépendamment des fichiers scannés. Le scan lit fichiers/tags sans réécrire les originaux. copy crée une destination distincte ; analyses, images, paroles et playlists peuvent créer des annexes explicitement demandées. L’[éditeur de tags administrateur](../server/library-tools.md) constitue une écriture distincte, explicitement revue, avec sauvegarde des fichiers d’origine.

## Vocabulaire du graphe

| Objet | Sens | Exemple |
| --- | --- | --- |
| Release / album | Édition avec positions de pistes et fichiers locaux | Un pressage CD d’album |
| Release group | Identité d’album commune aux éditions | L’album avant le choix de pressage |
| Recording | Une interprétation enregistrée | La même performance sur original et compilation |
| Track | Placement d’un enregistrement dans une édition | Piste 3 du disque 1 |
| Work | Une composition | Œuvre interprétée dans plusieurs enregistrements |
| Artiste / crédit / relation | Personnes, rôles et liens attribués | Guitariste, producteur, compositeur, membre |

Un titre ne suffit pas à créer une identité commune. Identifiants MusicBrainz et liens explicites distinguent éditions, performances et parties classiques. Copier Open/Continue pour une navigation précise.

<div id="four-persistent-stores" data-legacy-anchor></div>
<div id="quatre-magasins-persistants" data-legacy-anchor></div>

## Données persistantes

| Fichier | Contenu | Récupération |
| --- | --- | --- |
| `catalog.json` ou `catalog.sqlite3` | Graphe des tags et dossiers suivis/exclus | Reconstruire par scan ; fournir à nouveau les racines après reset |
| `conclusions.json` | Intégrité, empreintes, analyses importées/dérivées | Sauvegarder ; audio modifié = résultat obsolète |
| `user.json` ou `personal.sqlite3` avec marqueur dans `user.json` | Notes, étoiles, favoris, écoutes, collections, choix, objets physiques et préférences privés par propriétaire | Travail personnel irremplaçable à sauvegarder |
| `sources.json` | Propositions externes attribuées et décisions | Sauvegarder ; certains faits peuvent être récupérés à nouveau |
| `accounts.json` | Identités, rôles et vérificateurs de mots de passe privés | Sauvegarde privée ; la restauration invalide les sessions |
| `parental.json` | Politiques administrateur et consommation d’écoute | Sauvegarde privée, distincte des préférences personnelles |
| `integrity.json` | Références de hachage des originaux, observations et contrôles reprenables | Sauvegarder ; une nouvelle observation ne recrée pas une référence originale fiable |

[`migrate-sqlite`](../cli/migrate-sqlite.md) sélectionne le catalogue SQLite intégré. Le `catalog.json` conservé avant migration devient un instantané historique, pas le catalogue actif. Les photographies physiques gérées sont des originaux privés séparés ; la sauvegarde actuelle inclut celles qui restent référencées, tandis que les images partagées de la bibliothèque restent hors archive.

Les deux formats de catalogue refusent les propriétés connues dont le type est invalide, notamment les années, durées, indicateurs de compilation et attributs de crédit, au lieu de les remplacer ou de les supprimer silencieusement. Les champs optionnels historiques absents ou nuls conservent leurs valeurs par défaut. Charger un catalogue mal formé ne réécrit pas ses octets stockés.

Le code-barres et le support d’une édition peuvent provenir d’un morceau ultérieur lorsque le premier ne les renseigne pas. La première valeur disponible reste prioritaire. Cette règle vaut pour les fichiers ordinaires et les membres d’une image ; un scan normal reconstruit ces champs depuis les tags conservés, sans imposer leur relecture complète.

Les faits externes restent à côté des tags avec provenance/confiance. Une identité proposée/en conflit exige review avant de devenir un lien de confiance. Le Markdown personnel reste intact ; son rendu relève du client, pas d’une réécriture du stockage.

## Droits et cohérence

Le dossier musical exige lecture pour scan/lecture. Le dossier Aède exige lecture/écriture pour mises à jour et ne doit pas être modifiable par des tiers en mode serveur. Une création d’annexe demande aussi écriture à destination. Le serveur exécute les commandes déléguées avec les droits de son compte.

Ne pas supprimer `.aede.lock`, éditer les JSON actifs ni mélanger anciens exécutables et serveur actuel. Tous les écrivains actuels partagent un verrou. Sur Unix, le serveur coordonne les CLI compatibles via sa socket privée ; sans lui, elles tournent localement. Lire un ancien instantané ne signifie pas qu’une mise à jour est perdue.

## Portée d’une sauvegarde

`aede backup FICHIER` conserve le catalogue lisible et les données personnelles/sources/analyses dans un document portable versionné, avec comptes, données parentales et références d’intégrité originales. La version 6 inclut aussi les photographies référencées de la collection physique. Examiner les parties annoncées : la CLI peut omettre certains magasins illisibles pendant une récupération explicite ; des références d’intégrité ou photographies requises illisibles font refuser une archive incomplète. Le fichier ne copie pas musique/vidéo originales, images partagées, paroles annexes ni playlists sur disque. Les sauvegarder séparément et garder une copie hors machine. L’archive est privée : elle peut contenir vérificateurs de mots de passe et données de tous les propriétaires. `export` sert à inspecter/partager ; `rules` à reproduire des choix ; aucun ne remplace sauvegarde complète et originaux. Voir [backup](../cli/backup.md) pour les permissions et limites de récupération.

Préserver l’ancien état avant mise à jour/restauration. Répéter restore dans un dossier `--data` vide distinct. Le catalogue restauré est daté ; scan le rapproche des fichiers actuels. Voir [backup](../cli/backup.md), [restore](../cli/restore.md), [sources](../cli/sources.md), [review](../cli/review.md).
