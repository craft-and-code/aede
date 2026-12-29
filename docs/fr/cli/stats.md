# stats — Comprendre les statistiques

stats donne séparément le nombre de fichiers audio et de pistes. Une image disque peut contenir plusieurs pistes. Le total des artistes d’album inclut toutes les personnes créditées à ce titre et les artistes principaux déduits des tags de piste. Les catégories sans perte, haute résolution et avec perte décrivent les fichiers ; elles ne prouvent ni qualité audible ni origine de l’enregistrement.

Après le premier scan, vérifier que les volumes correspondent aux dossiers attendus. La pagination s’applique séparément à chaque liste secondaire (formats, qualité, fréquences, décennies, pays, rôles et classements), en affichage humain comme en JSON. Les totaux et proportions de la bibliothèque restent complets. --json fournit un rapport structuré ; stats ne possède pas d’option d’export --output. La redirection du terminal peut enregistrer sa sortie.

En JSON, `top.artists` classe les interprètes, `top.writers` les auteurs et producteurs, et `top.genres` les genres. Chaque ligne donne le nom (`name`) et le nombre de pistes (`tracks`). Le classement des auteurs et producteurs compte les pistes créditées pour l’écriture, la composition, les paroles, l’arrangement ou la production. L’ingénierie du son et le mixage figurent dans le détail des rôles.

Les crédits d’écriture et de production portés par une édition, un enregistrement ou une œuvre comptent pour les pistes correspondantes. Un interprète crédité sur un enregistrement compte pour ses pistes locales. Chaque classement compte une personne une fois par piste, même si plusieurs crédits décrivent sa contribution.

La complétude des années mesure la part des pistes dont les propres métadonnées fournissent une année exploitable, y compris les pistes hors album.

La complétude MusicBrainz compte les pistes qui portent un identifiant d’enregistrement au format UUID. Le rapport s’appuie sur les tags locaux, sans requête vers MusicBrainz.

Les décennies suivent l’ordre chronologique. Les albums sans année figurent à la fin. Un codec vide figure sous `unknown` et un fichier avec pertes dont le débit est absent ou nul reste dans la catégorie `Unknown`. La répartition par fréquence d’échantillonnage comprend uniquement les valeurs positives.

Un fichier sans perte entre dans la catégorie « qualité CD » lorsque sa fréquence d’échantillonnage et sa profondeur en bits sont connues. Une seule de ces valeurs peut suffire à établir la haute résolution. Si les informations ne suffisent à aucune des deux catégories, la qualité reste `Unknown`.

Les codes pays utilisent deux lettres ASCII. Si une donnée conservée fournit un code invalide, Aède peut utiliser le nom de la zone lorsqu’il est valide, dans les statistiques et les filtres.

Un WAV extensible dont l’identifiant de format est inconnu (`wav_0xfffe`) reste dans la catégorie `Unknown` même si son débit est disponible. Les tableaux de pistes et d’albums laissent le champ `lossless` indéterminé lorsque c’est la seule information disponible sur l’encodage.

Le poids du dossier de données inclut le catalogue JSON ou SQLite actif et ses fichiers de reprise, `conclusions.json`, `integrity.json`, `user.json`, `sources.json`, ainsi que `personal.sqlite3` et son journal d’annulation s’ils sont présents. Les durées et tailles cumulées plafonnent au plus grand entier pris en charge si des mesures malformées ou importées dépassent cette capacité ; les valeurs usuelles sont additionnées exactement.

Aucune métadonnée ni musique n’est modifiée. Si un nombre surprend, consulter roots et doctor, puis refaire un scan. Un catalogue absent demande un scan ; --data ne désigne pas le dossier musical à lire.

## Syntaxe et arguments

```text
aede stats
```

Aucun argument positionnel ; les statistiques concernent le dossier de données choisi.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--limit N` | Afficher au plus N lignes par liste secondaire ; entier strictement positif. Valeur par défaut : 10. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes à partir de l’offset demandé. Incompatible avec --limit. |
| `--json / -j` | Produire les statistiques structurées avec la même pagination des listes. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede stats
aede stats --json
aede stats --json > stats.json
```

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[scan](scan.md), [doctor](doctor.md).

Guide détaillé existant : [library.md](../../library.md).
