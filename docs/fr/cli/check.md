# check — Vérifier l’intégrité

check relit les sommes intégrées aux conteneurs pris en charge : CRC des trames FLAC et des pages Ogg Vorbis/Opus. Il détecte les dégâts couverts par ces sommes. MP3, MP4, WAV et AIFF ne fournissent pas de somme compatible avec cette vérification : « aucune somme » ne signifie pas « vérifié sain ».

Un verdict est réutilisé si le fichier est présent et si sa taille et sa date de modification correspondent au catalogue. Un fichier absent ou modifié apparaît comme non vérifié, et ce contrôle des métadonnées conserve le verdict mémorisé. --full relit tout le périmètre, utile après un soupçon de panne de disque. Un dossier facultatif restreint la sélection. Scanner les fichiers nouveaux ou modifiés avant de les vérifier.

Pour un dossier indexé via un lien symbolique, le lien et le chemin du dossier physique permettent de sélectionner ses fichiers.

Les tableaux humains de verdicts en cache, décodage et fichiers illisibles affichent littéralement les chemins et raisons externes, même s’ils ressemblent à du style ANSI. Aède garde ses propres titres/styles ; `--no-color` ne supprime pas de caractères source. Le JSON de décodage conserve les valeurs exactes des chemins et messages originaux.

Pour le contrôle des conteneurs, --threads est vérifié même si la sélection est vide ou si tous ses verdicts sont en cache. Zéro conserve le choix automatique ; un entier strictement positif demande ce nombre de travailleurs.

Le décodage complet avec `--decode-test` traite un fichier à la fois et refuse l’option explicite `--threads`, même avec une valeur numérique valide.

Le décodage complet utilise un instantané du catalogue sans prendre le verrou d’écriture du dossier de données ni lire les conclusions enregistrées. Il reste donc disponible quand `conclusions.json` est illisible. Le contrôle des sommes des conteneurs continue d’utiliser le magasin de conclusions.

Chaque lot enregistre ses verdicts dans `conclusions.json`. Le catalogue JSON ou SQLite conserve sa révision. Les verdicts deviennent obsolètes si la source change. Ce contrôle diffère de la vérification MD5 du FLAC décodé ou de l’analyse d’origine audio de FlacCompagnon. Il ne répare ni ne remplace les fichiers abîmés. Sauvegarder aussi les originaux.

## Syntaxe et arguments

```text
aede check [folder…]
```

Zéro ou plusieurs dossiers contenant de l’audio catalogué. Sans argument : tout le catalogue.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--full` | Relire les sommes de tous les fichiers sélectionnés, même avec verdict existant. |
| `--threads N` | Nombre de traitements parallèles. Un entier positif fixe ce nombre ; 0 ou l’option omise utilise le parallélisme disponible du processeur, avec quatre traitements si cette information est indisponible. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede check
aede check "$HOME/Music/Jazz" --full
aede check --threads 4
```

## Résultat et erreurs

Lire les verdicts, catégories endommagé/sans somme/illisible comprises. Le traitement check actuel peut finir avec code 0 malgré des fichiers illisibles ou verdicts endommagés : la réussite du processus ne prouve pas leur santé. Arguments invalides et erreurs de catalogue/stockage restent refusés.

Le flux complet doit respecter la limite actuelle de lecture de 2 Gio : audio FLAC après les métadonnées, ou fichier Ogg entier. Les flux plus grands et les fichiers dont la taille change pendant la lecture sont signalés en erreur, sans nouveau verdict. Une lecture partielle ne peut pas produire un verdict intact. Pour un fichier inchangé, `--full` force une nouvelle lecture avec la limite actuelle.

Une relecture échouée retire l’ancien verdict de ce fichier, pour qu’une prochaine tentative reste possible. Les autres conclusions et les fichiers pas encore tentés sont conservés. Les anciennes versions pouvaient garder un verdict limité au préfixe à la limite de lecture ; utiliser `--full` sur les dossiers contenant de gros fichiers contrôlés par ces versions.

## Pour continuer

[scan](scan.md), [analyze](analyze.md), [copy](copy.md).

Guide détaillé existant : [integrity.md](../../integrity.md).

## Test complet de décodage

`aede check --decode-test [fichier-ou-dossier…]` relit et décode toute la sélection sans lecture audio ni écriture des fichiers. Pour le FLAC natif et le FLAC dans Ogg, Aède appelle `flaccompagnon_core::decode::verify_flac_md5`, l’entrée Rust commune du crate Analyse, sans lancer le programme externe `flac`. Le FLAC dans Matroska utilise le décodeur natif de ce conteneur. Un décodage complet peut alors réussir sans validation MD5. Les autres formats utilisent le décodeur habituel. Le rapport nomme le vérificateur et précise si le MD5 a été vérifié. Un fichier illisible, modifié ou refusé entraîne un échec après le rapport des autres fichiers. Les conclusions CRC et analyses enregistrées ne sont pas remplacées. Un chemin exact encore enregistré dans le catalogue reste sélectionnable après disparition du fichier : son verdict `ko` accompagne les autres résultats. Les chemins absents inconnus et les dossiers absents restent refusés ; la sélection du contrôle ordinaire est inchangée.

Avant le décodage, la taille et la date de modification du fichier doivent correspondre à celles du catalogue, avec la fraction de seconde si elle est disponible. Relancer `aede scan` si le fichier a changé. Sous Unix, le contrôle compare aussi le périphérique et l’inode avant et après le décodage. Un remplacement pendant le décodage entraîne un échec même si ces dates et tailles sont identiques.

Si un fichier disparaît ou change pendant un décodage qui échoue, le rapport signale le changement de source. Si le fichier est resté intact pendant la lecture, le rapport garde l’erreur de décodage d’origine.

Le décodage d’une source hors FLAC doit produire au moins une trame audio. Un fichier WAV réduit à son en-tête reçoit un verdict d’échec.

`--json` est disponible uniquement avec `--decode-test`. La réponse version 1 contient un tableau `files` : `path` exact, `status` (`ok` pour une empreinte vérifiée, `no_hash` pour un décodage réussi sans vérification de l’empreinte, `ko` pour un échec), `verifier` et éventuellement `message` pour une erreur. Même en cas de sortie non nulle, le rapport par fichier est complet. Aucun résultat n’est enregistré dans le catalogue.

Les échecs du vérificateur externe incluent son diagnostic en texte, de taille limitée, avec une indication explicite si tronqué. Le flux complet est consommé sans accumulation illimitée en mémoire. Ce diagnostic reste ponctuel.
