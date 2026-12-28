# artist — Explorer un artiste

artist ouvre un artiste local par nom ou identifiant MusicBrainz. La carte distingue discographie, apparitions invitées, compilations, écriture/production et collaborations, plutôt que tout mélanger dans une liste d’albums.

La recherche locale privilégie un nom canonique exact, puis un alias conservé exact, avant les correspondances partielles sur les noms et alias. Un alias ambigu conserve tous ses candidats sans choisir silencieusement un artiste. Les annotations d’artiste utilisent la même recherche.

Les noms d’artiste tels que `!!!` conservent leur orthographe littérale dans le catalogue et la recherche. Un scan normal reconstruit ces identités à partir des tags conservés.

--role limite les contributions, --with sélectionne les pistes communes à un autre artiste local, --members montre les membres datés. Les albums peuvent déduire la formation de leur année à partir des dates sourcées ; aucune formation historique n’est inventée.

Dans `--members`, la mention `local` exige que l’identité désigne un seul artiste du catalogue. Elle reconnaît les redirections MusicBrainz vérifiées et fiables. Les anciens identifiants sont comparés littéralement.

Pour un artiste local, --role réunit les crédits des tags et les crédits sourcés fiables résolus sans ambiguïté vers cet artiste : crédits d’enregistrement, interprétations concernées par une composition et crédits d’une édition. Cette résolution utilise le MBID exact ou une redirection vérifiée et fiable ; un crédit manuel nommé explicitement peut conserver l’artiste local choisi sans MBID. Plusieurs preuves ne dupliquent pas une piste. Un nom identique ne suffit pas à joindre une autre identité source ; les propositions en attente, rejetées ou exclues individuellement restent hors de la sélection.

Les sélecteurs d’identifiant d’artiste, y compris --with, reconnaissent les variantes de casse des UUID valides et les redirections canoniques fiables sans modifier les tags. Les anciens crédits utilisant un alias vérifié retrouvent encore l’artiste local après le passage de ses tags à l’identifiant canonique. Un tag local correspondant sans ambiguïté reste une sélection locale exacte même si les destinations d’une identité sourcée sont ambiguës. Les redirections en attente ou rejetées et les destinations ambiguës ne rattachent pas un crédit sourcé à cet artiste ; un sélecteur de tag local ambigu est refusé. Le regroupement des contributeurs conserve tous les enregistrements crédités lorsque les UUID diffèrent seulement par leur casse.

Avec `--discover`, Aède propose jusqu’à huit artistes liés et huit artistes similaires, sans doublons. Chaque résultat donne une édition de la bibliothèque et explique le rapprochement. L’appartenance à deux groupes ne prouve pas une participation au disque proposé. La commande consulte les crédits et les mesures déjà disponibles, respecte les pistes masquées du compte local et ne contacte aucun service. Utiliser un artiste local, avec une sortie texte ou `--json` sur la sortie standard. La pagination, `--all`, `--output`, CSV et M3U sont refusés.

Choisir une seule question parmi --role, --with, --members et --discover ; les combinaisons sont refusées. Sur la carte locale ordinaire, --limit/--offset paginent chaque tableau d’albums séparément (50 lignes par défaut) et les collaborateurs (20 par défaut). Avec --role ou --with, ils paginent le tableau de pistes ; CSV/JSON/M3U exportent aussi cette sélection de pistes paginée. Les exports ordinaires paginent les pistes interprétées par l’artiste. --all retire ces limites. Les totaux décrivent toujours la sélection complète. --members présente toutes les relations datées et refuse les options d’export et de pagination.

Un contributeur présent seulement dans des crédits de confiance possède une carte de source. Utiliser son MBID si un homonyme local existe. --members/--with exigent des artistes locaux et sont refusés sur cette carte externe. CSV/M3U sélectionnent les pistes pertinentes, pas la biographie. La provenance reste visible ; Continue propose les objets voisins.

Sur cette carte de source, --limit/--offset paginent les exports de pistes et chaque tableau d’albums/crédits indépendamment, avec 30 lignes par défaut. Les crédits sont triés avant la pagination. Les totaux et les liens Continue décrivent toujours la sélection complète ; --all retire la limite en conservant un décalage explicite.

## Syntaxe et arguments

```text
aede artist <name|MusicBrainz artist ID>
```

Un nom d’artiste ou identifiant MusicBrainz. Remplacer l’identifiant d’exemple.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--csv` | Produire un tableau CSV de ce résultat pour un tableur ; choisir un seul format de sortie. |
| `--m3u` | Produire une playlist M3U des pistes locales sélectionnées. Elle contient des chemins, pas une copie de la musique. |
| `--output FILE / -o FILE` | Écrire l’export dans FICHIER plutôt que dans le terminal. Une sélection exige --csv, --json ou --m3u ; les exports propres à une commande suivent leurs règles. |
| `--role ROLE` | Garder les personnes ou contributions portant ce rôle ; avec credit, définir le nouveau rôle. |
| `--discover` | Artistes liés et similaires avec leurs albums et les motifs du choix. |
| `--members` | Afficher les membres datés d’un groupe selon les sources de confiance. Nécessite un artiste local. |
| `--limit N` | Afficher au plus N lignes ; entier strictement positif. La limite par défaut dépend de la page, généralement 50. |
| `--offset N` | Ignorer N lignes avant le résultat ; N commence à 0. L’ordre reste déterministe. |
| `--all` | Afficher toutes les lignes. Incompatible avec --limit. Certaines commandes incluent aussi des catégories habituellement masquées, précisées ci-dessous. |
| `--json / -j` | Produire le résultat structuré JSON. Avec analyze, enregistrer des rapports plutôt que changer l’affichage du terminal. |
| `--separator ";" / --separator tab` | Uniquement avec --csv : virgule par défaut, un caractère comme ;, ou tab pour des tabulations. Entourer ; de guillemets dans le terminal. |
| `--with NAME` | Afficher les pistes partagées avec un autre artiste local. Les deux artistes doivent être locaux. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede artist "Miles Davis"
aede artist "Miles Davis" --with "John Coltrane"
aede artist "A band" --members
aede artist "A band" --discover --json
aede artist MUSICBRAINZ_ARTIST_ID
```

Les valeurs ID en majuscules sont des exemples. Copier le vrai identifiant affiché ; ne pas saisir l’exemple ni des chevrons.

## Résultat et erreurs

La sortie décrit l’opération ou les données choisies. Lire avertissements et bilan du travail conservé ; finir le processus ne garantit ni intégrité indépendante ni qualité sonore. Erreurs de syntaxe/options : généralement code 2 ; échecs de traitement : généralement code 1. Une interruption locale diffère d’une tâche serveur déléguée, comme expliqué dans [cancel](cancel.md).

## Pour continuer

[artists](artists.md), [album](album.md), [relations](relations.md).

Guide détaillé existant : [browsing.md](../../browsing.md).
