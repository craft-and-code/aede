# integrity — Comparer le SHA-256 du fichier complet

```sh
aede integrity "/Musique/Exemple.flac" --json
aede integrity "/Musique/Exemple.flac" SHA256_CONNU --json
```

Lit un fichier ordinaire explicite, sans le modifier ni ouvrir le catalogue. Le troisième argument facultatif est une référence SHA-256 de 64 chiffres hexadécimaux obtenue précédemment à partir d’une copie de confiance. `--json` affiche version, périmètre, algorithme, statut, nombre d’octets, empreinte calculée et référence éventuelle. Sans référence, le statut est `missing_reference`, jamais `verified`. Une différence affiche `failed` et termine en échec. Référence invalide, annulation et modification pendant la lecture ne peuvent certifier la comparaison. `--data` est refusé.

Cette lecture complète explicite inclut les tags, les illustrations, le conteneur et l’audio. Elle est indépendante des CRC/MD5 du décodeur, des mesures de loudness album et du transport de lecture. Une première empreinte permet de détecter les changements ultérieurs ; elle ne prouve pas que la copie initiale était correcte. Conservez cette référence séparément avec vos sauvegardes. La lecture audio ne relit pas implicitement tout le fichier une seconde fois.
