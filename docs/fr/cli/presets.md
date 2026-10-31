# presets — Préréglages DSP locaux partagés

La CLI, Phémios et FlacCompagnon utilisent la même bibliothèque privée de l’utilisateur du système, indépendante du catalogue et du compte serveur. Les modèles Neutral et Peak protection sont en lecture seule ; dupliquez-les pour créer un réglage personnel. Modifier la bibliothèque ne change jamais le lecteur en cours.

```sh
aede presets list
aede presets copy builtin-protected "Écoute"
aede presets rename user-1 "Bureau"
aede presets export user-1 > bureau-preset.json
aede presets import autre-preset.json
aede presets profile user-1 > profil.json
aede presets save "Voyage" --dsp-profile profil.json
aede presets replace user-1 --dsp-profile profil.json --yes
aede play --dsp-preset user-1 "/Musique/Album exemple"
aede presets delete user-1 --yes
```

`--json` produit une liste exploitable par un script. `export` écrit le préréglage nommé sur la sortie standard ; `profile` écrit uniquement son profil de lecture, compatible avec `--dsp-profile`. L’import conserve les coefficients des réponses impulsionnelles et l’attribution éventuelle, crée un identifiant local et refuse les conflits de noms. Une version inconnue provoque une erreur sans effacer les données existantes. Supprimer ou remplacer un préréglage exige `--yes`.

Le répertoire commun est `~/Library/Application Support/aede/dsp-presets` sous macOS, `%APPDATA%/aede/dsp-presets` sous Windows, et `$XDG_CONFIG_HOME/aede/dsp-presets` (sinon `~/.config/aede/dsp-presets`) sur les autres systèmes. La variable `AEDE_PRESETS_DIR` permet de désigner explicitement une bibliothèque isolée par un chemin absolu. `--data` est refusé ici : cette option sélectionne un catalogue, pas les réglages du lecteur.

`--dsp-preset` suit le chemin DSP partagé et refuse un profil fichier simultané, les réglages séparés de tonalité/normalisation, la simple liste des appareils et les politiques exigeant les bits originaux. Les fichiers audio, leurs tags et les analyses originales restent inchangés.

## Importer un réglage AutoEq préparé

`aede presets import-autoeq "Casque de studio" studio-parametric.txt` crée un nouveau préréglage protégé sans modifier la lecture. L’importeur partagé lit une ligne explicite `Preamp: n dB` puis 1 à 32 filtres numérotés consécutivement au format `Filter n: ON|OFF PK|LSC|HSC Fc n Hz Gain n dB Q n`. Les filtres OFF et les commentaires `#` sont conservés. Le texte UTF-8 est limité à 64 Kio ; unités, commandes ou formes inconnues et valeurs hors limites provoquent une erreur. Le préampli reste compris entre −12 et +12 dB, les gains entre −24 et +24 dB, Q entre 0,1 et 20 et les fréquences conservées entre 10 et 96000 Hz ; les filtres actifs doivent aussi respecter Nyquist à la lecture. Aucune valeur n’est écrêtée ni aucune bande supprimée silencieusement.

Le préréglage conserve les réglages d’origine et leur attribution lors des exports/imports. Les modifications ultérieures sont distinguées de cette origine. Les deux éditeurs partagés permettent de prévisualiser et modifier le profil avant application explicite. Cet import local ne dépend ni du catalogue ni d’un service réseau.


## Rechercher des profils AutoEq préparés

`aede presets search-autoeq "HD 650" --json` charge explicitement le catalogue de référence s’il est absent, puis recherche localement. Un `OFFSET` numérique facultatif choisit la page suivante ; `refresh-autoeq QUERY [OFFSET]` recharge explicitement l’index de référence. La réponse fournit sa `revision`, les variantes de source/mesure et les identifiants numériques. Transmettez ces deux valeurs à `aede presets download-autoeq REVISION ID "Casque de studio"` pour télécharger exactement cette sélection et créer un nouveau préréglage protégé. Aucun préréglage existant n’est remplacé et la lecture ne change pas. Les termes de recherche restent locaux. Le téléchargement demande seulement le chemin du profil public choisi ; aucun fichier audio ni métadonnée de bibliothèque n’est envoyé.

Le catalogue, son cache et l’attribution sont communs aux deux éditeurs. Le cache reste utilisable hors ligne ; réglages incompatibles, erreurs réseau/cache et révisions différentes sont refusés explicitement. La source officielle et sa révision restent dans les exports portables. Voir le [service de catalogue](../../design/shared-audio.md#explicit-autoeq-catalogue-service).

L’accès en ligne utilise la fonctionnalité partagée `network`, activée par `fetch` dans la CLI. Sans elle, le cache existant reste utilisable et une entrée absente provoque une erreur explicite.

## Inspecter un préréglage de lecture

`aede presets inspect ID RATE` fournit l’aperçu JSON commun EQ/effets à une fréquence PCM explicite, sans lecture ni accès réseau. Il contient les réglages, limites et profils du crossfeed avancé, la latence/réserve du limiteur et le résumé, l’enveloppe et la réponse fréquentielle de toute IR adaptée. Il s’agit d’un aperçu du profil, pas d’une mesure matérielle. Exemple : `aede presets inspect builtin-protected 48000 > reponse.json`.
