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
