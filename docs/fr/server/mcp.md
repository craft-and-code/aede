# Compagnon MCP

`aede-mcp` est désormais une crate du workspace Aède, dans `crates/aede-mcp`. Son exécutable partage la version d’Aède et propose deux configurations **stdio** séparées. L’ancien compagnon privé, ses trois outils de lecture et leurs tests sont intégrés dans cette crate. Le projet voisin est une copie historique. Les deux configurations définissent les droits d’accès, pas une séparation entre sources publiques et privées ; les fichiers de session et descripteurs Phémios restent des données locales privées.

Cette rubrique comprend [l’installation dans Codex](../mcp/install.md) et [les commandes, la lecture et le dépannage](../mcp/usage.md).

## Accès à toute la CLI locale

Les commandes, alias et options sont transmis à la vraie CLI : recherche, scan, récupération de métadonnées, analyses, lecture, exports, copies, sauvegardes, comptes et serveur. Les règles et confirmations restent celles de la CLI. Le MCP ne réimplémente pas le moteur.

```json
{
  "command": "/chemin/vers/aede-mcp",
  "env": {
    "AEDE_MCP_DATA": "/chemin/vers/les-donnees-du-catalogue",
    "AEDE_MCP_CLI": "/chemin/vers/aede"
  }
}
```

Les chemins sont absolus. Le dossier du catalogue doit être exprimé en UTF-8. Le compagnon refuse de se lancer lui-même comme CLI. Il refuse aussi un environnement où `AEDE_DELEGATED_CHILD` est définie, car un processus délégué peut imposer un autre catalogue et simuler un terminal. Sans `AEDE_MCP_CLI`, le compagnon utilise `aede` (`aede.exe` sous Windows) placé à côté de lui. Le catalogue est fixé par la configuration et ne peut pas être remplacé avec `--data`. Les autres chemins relatifs partent du répertoire de lancement du compagnon ; préférez des chemins absolus.

Ce mode a les droits de l’utilisateur du système, comme une exécution d’Aède dans un terminal. **Il ne s’exécute pas avec les restrictions d’un compte HTTP supervisé.** Utilisez le mode de consultation ci-dessous si vous avez besoin de cette limite. Une configuration mélangeant les deux modes est refusée.

Trois outils gèrent les tâches CLI courtes et longues :

- `aede_command` reçoit `arguments`, une liste exacte d’arguments sans le nom de l’exécutable, et éventuellement `input`, un texte fini pour l’entrée standard. Par exemple `{"arguments":["help"]}`, puis `{"arguments":["help","scan"]}` et `{"arguments":["scan","/musique","--json"]}`.
- `aede_job` reçoit le numéro `job` retourné et fournit la progression, le code de sortie, le succès ou l’échec et les sorties texte.
- `aede_stop` arrête uniquement un processus lancé par ce MCP et son groupe de processus. Les changements déjà enregistrés ne sont pas annulés.

Aucun shell n’interprète les arguments. Les guillemets d’un terminal ne doivent pas entourer artificiellement chaque argument. Le MCP n’ajoute jamais de confirmation à votre place. Le client doit demander votre accord avant une action sensible, comme avec les autres outils MCP.

Interrogez `aede_job` jusqu’à `running: false`, `complete: true` dans les deux sorties et `input_complete: true`. Un scan, une analyse ou un serveur peut continuer au-delà d’un appel d’outil. Quatre tâches peuvent fonctionner simultanément et seize résultats sont conservés. Un échec au lancement garde les résultats précédents. Si vous arrêtez un groupe de processus, `success` vaut `false` même si le programme principal avait déjà renvoyé le code zéro. Chaque sortie garde ses derniers 256 Kio, avec un indicateur de troncature et son volume total ; les exports complets utilisent les options de fichier de la CLI. Les limites sont 1 024 arguments, 128 Kio au total et 1 Mio d’entrée texte. L’interface graphique du terminal n’est pas affichée dans MCP : utilisez les options non interactives existantes ou une entrée texte finie. Fermer l’entrée du MCP arrête ses tâches locales encore actives. Si le client garde la sortie ouverte sans la lire, le serveur interrompt les écritures bloquées après le délai prévu pour transmettre les dernières réponses. Si la CLI délègue une opération à un serveur Aède déjà lancé, arrêter son client local ne termine ni ce serveur indépendant ni sa tâche : utilisez alors la commande CLI `cancel`, comme depuis un terminal.

## Application et lecteur intégré de Phémios

Avec une version de Phémios annonçant `local_player_control_v1`, ajoutez `AEDE_MCP_PHEMIOS` au profil CLI. Cette variable désigne le fichier privé `phemios-player.json` dans le dossier de données du moteur intégré. Phémios le publie pendant la connexion du compte local ou serveur sélectionné et autorisé et le retire lors du remplacement de ce compte ou de sa fermeture.

Le quatrième outil, `phemios_control`, accepte `status`, `play`, `pause`, `resume`, `next`, `previous` et `stop`. Pour `play`, indiquez soit une référence Aède exacte non qualifiée d’album, d’artiste, de piste ou de collection dans `reference`, soit une recherche littérale d’album dans `query`. Une recherche doit avoir exactement un résultat visible. Les autres actions ne prennent ni référence ni recherche. La lecture utilise le compte et le lecteur existants de Phémios : liste, onde, contrôles et preuves d’écoute suivent leur fonctionnement habituel.

Une version de Phémios annonçant `local_application_control_v1` ajoute `phemios_application`. Ses commandes typées couvrent la navigation, les filtres, les préférences non secrètes, la file, le volume, la position, les radios, les podcasts, MTV, les annotations, les sorties TV, les ambiances, les visionneuses d’images originales et l’éditeur de tags. Elles utilisent le compte local ou serveur sélectionné dans l’App et ses contrôleurs existants. Les tâches CLI conservent leur catalogue local configuré et leur autorité d’opérateur.

Le compte administrateur connecté peut utiliser `file_tags` pour consulter les fichiers et leurs images intégrées, préparer des modifications et ouvrir leur validation. Chaque lot est confirmé dans Phémios. Un administrateur secondaire saisit le mot de passe du principal pour chaque lot, et Aède le vérifie à l’écriture. Le compte principal confirme sans mot de passe. Le MCP ne propose ni commande d’écriture, ni paramètre de mot de passe. Consultez les [étapes de validation des tags dans Phémios](../mcp/usage.md#préparer-une-validation-de-tags).

Le relais ne transmet aucun jeton HTTP au modèle et n’expose ni commande système, ni IPC/HTTP arbitraire, ni saisie d’identifiants. Le descripteur privé identifie l’installation gérée ; TCP reste en boucle locale. Chaque demande capture une inscription de la fenêtre principale et sa session/source native. Le remplacement du descripteur invalide les anciens relais. Les messages sont bornés à 16 Kio, les réponses à 32 Kio, avec quatre connexions et vingt secondes pour l’acquittement. Consultez l’état avant de répéter une action après un délai expiré.

Voir la [configuration de Phémios](../mcp/install.md#piloter-phémios) et les [exemples de commandes du lecteur](../mcp/usage.md#dans-phémios). La reconnaissance du Chromecast et le remplacement d’une lecture restent explicites. AirPlay conserve le sélecteur Apple de l’App ; l’acceptation matérielle reste distincte des tests du protocole.

Dans ce mode, `aede_command` exige le nom de la commande CLI en premier et refuse la lecture CLI autonome ; l’aide et la liste des sorties restent consultables. Une ancienne App, une session verrouillée ou un relais absent provoquent une erreur, jamais le lancement d’un second lecteur. Sans `AEDE_MCP_PHEMIOS`, la lecture CLI autonome conserve son comportement. Le mode de consultation HTTP reste séparé et ne peut pas activer ce relais.

## Consultation limitée au compte Aède

L’outil `artist_discovery` reçoit le champ `reference` d’un artiste trouvé par `search_catalogue`. Il renvoie les artistes liés et similaires avec leurs albums et les raisons de chaque choix. En mode local, envoyer `["artist","A band","--discover","--json"]` à `aede_command` et suivre le résultat avec `aede_job`.

Les outils HTTP `search_catalogue`, `artist_discovery`, `credit_coverage` et `compare_editions` consultent le catalogue visible du compte. Ce mode ne donne accès à aucune commande locale, modification, lecture ou administration.

Démarrez le [serveur HTTP local](start.md), récupérez un [jeton de session](accounts.md) pour un compte dédié (auditeur possible), puis enregistrez uniquement ce jeton dans un fichier privé, avec les permissions `0600` sous Unix.

```json
{
  "command": "/chemin/vers/aede-mcp",
  "env": {
    "AEDE_MCP_URL": "http://127.0.0.1:8787",
    "AEDE_MCP_TOKEN_FILE": "/chemin/prive/aede-mcp.token"
  }
}
```

Le compagnon vérifie la session avant chaque consultation. Le fichier de jeton doit être un fichier ordinaire privé : un tube nommé ou un autre fichier spécial est refusé avant son ouverture. Les trois outils annoncent explicitement leur caractère de consultation sans modification dans leurs annotations MCP. Le serveur applique les droits du compte et le contrôle parental. L’adresse doit être une origine HTTP numérique en boucle locale, sans redirection, identifiant ni chemin. Un jeton expiré ou révoqué reste une erreur jusqu’à son remplacement. Votre client MCP peut transmettre les résultats au modèle configuré selon ses propres réglages.

## Compilation et distribution

Aède et Zénodote partagent le [transport stdio et le suivi des tâches](../../../crates/aede-mcp-runtime/README.md). Aède conserve ses outils, le relais Phémios et le profil avec compte. Le lancement refuse un fichier ordinaire comme dossier de données et, sous Unix, une CLI sans droit d’exécution. La commande `cargo test -p aede-mcp-runtime -p aede-mcp --locked` vérifie les deux crates.

`cargo build -p aede-mcp -p aede-cli --locked` compile les deux exécutables. Ils sont construits et inclus ensemble dans les archives CLI, avec les notices des dépendances. Aucun dépôt privé, jeton GitHub ou téléchargement séparé n’est nécessaire.

Les contrôles du dépôt vérifient les profils, le protocole, les erreurs, les sorties bornées, l’arrêt des tâches et les mêmes requêtes qu’en CLI, sur des comptes et fichiers temporaires. La validation des binaires Windows/Linux et de la lecture sur matériel reste propre à chaque environnement. Le [contrat technique](../../server/mcp.md) détaille les limites et la vérification.
