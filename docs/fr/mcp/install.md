# Installer et connecter le compagnon MCP

[Profils et droits](../server/mcp.md) · [Commandes et dépannage](usage.md)

Aède fournit l’exécutable stdio `aede-mcp`, dans sa propre crate du workspace. Le client MCP le démarre sur votre ordinateur ; il n’y a pas d’adresse MCP publique à coller dans un connecteur distant.

## Préparer les exécutables et le catalogue

Utilisez `aede` et `aede-mcp` provenant de la même archive CLI ou de la même compilation :

```sh
cargo build --release --locked -p aede-cli -p aede-mcp
```

Une compilation produit `target/release/aede` et `target/release/aede-mcp` (`.exe` sous Windows). Conservez les deux dans un emplacement stable. Recompiler une autre copie ne met pas à jour les exécutables déjà configurés dans le client MCP.

`AEDE_MCP_DATA` désigne le **dossier des données du catalogue**, qui contient le catalogue et les données personnelles. Ce n’est pas le dossier contenant les fichiers audio. Pour utiliser le moteur intégré de Phémios, indiquez son véritable dossier de données. Sur macOS, il se trouve habituellement dans `~/Library/Application Support/fr.craftandcode.phemios/local-engine/engine` ; remplacez `~` par le chemin absolu du dossier utilisateur dans la configuration MCP. Il n’est pas nécessaire de créer un second catalogue vide.

## Configurer Codex

La configuration se fait dans **Codex**, pas dans Phémios. Ajoutez ce bloc à `~/.codex/config.toml`, en conservant les entrées existantes et en remplaçant chaque chemin d’exemple :

```toml
[mcp_servers.aede]
command = "/chemin/vers/bin/aede-mcp"

[mcp_servers.aede.env]
AEDE_MCP_CLI = "/chemin/vers/bin/aede"
AEDE_MCP_DATA = "/chemin/vers/donnees-du-catalogue"
```

Autre possibilité, si la CLI Codex est installée :

```sh
codex mcp add aede --env AEDE_MCP_CLI=/chemin/vers/bin/aede --env AEDE_MCP_DATA=/chemin/vers/donnees-du-catalogue -- /chemin/vers/bin/aede-mcp
codex mcp list
```

Dans un terminal, entourez de guillemets un argument complet si son chemin contient des espaces. Après un changement d’exécutable ou d’environnement, redémarrez le serveur MCP dans Codex, ou Codex lui-même si la session conserve l’ancienne connexion. Ce profil stdio local ne demande ni jeton HTTP Aède ni clé API Google/OpenAI ; la connexion et l’abonnement du client assistant restent distincts.

Le [guide MCP officiel de Codex](https://learn.chatgpt.com/docs/extend/mcp) décrit le fichier de configuration, l’enregistrement en CLI et les réglages du client.

### Piloter Phémios

Pour utiliser son lecteur, recompilez Phémios avec le relais `local_player_control_v1`, puis ajoutez cette variable dans le même bloc `[mcp_servers.aede.env]` :

```toml
AEDE_MCP_PHEMIOS = "/chemin/vers/donnees-du-catalogue/phemios-player.json"
```

Le dossier doit être celui du moteur intégré sélectionné par `AEDE_MCP_DATA`. Ouvrez Phémios, connectez le compte local ou serveur sélectionné dans l’App et redémarrez MCP dans Codex. Demandez ensuite l’état avec `phemios_control` et `{"action":"status"}`. Une ancienne version de Phémios ne produit pas ce fichier ; ne le créez pas manuellement. En mode intégré, les demandes de lecture passent par `phemios_control` et le lecteur CLI indépendant est refusé.

## Vérifier la connexion

Demandez à l’assistant de consulter l’aide, puis de lire les statistiques de la bibliothèque :

```json
{"arguments":["help"]}
```

```json
{"arguments":["stats","--json"]}
```

Ces objets sont les entrées de `aede_command`. Suivez chaque numéro `job` avec `aede_job` : voir les outils ne suffit pas à prouver que le catalogue choisi est lisible. Vérifiez que les statistiques correspondent à la bibliothèque attendue avant de demander une modification.

## Claude et autres clients locaux

Le compagnon utilise MCP standard sur stdio, indépendamment de Codex et du modèle choisi. Claude Desktop utilise une entrée `mcpServers` dans sa configuration MCP :

```json
{
  "mcpServers": {
    "aede": {
      "command": "/chemin/vers/bin/aede-mcp",
      "env": {
        "AEDE_MCP_CLI": "/chemin/vers/bin/aede",
        "AEDE_MCP_DATA": "/chemin/vers/donnees-du-catalogue"
      }
    }
  }
}
```

Pour Claude Code : `claude mcp add --scope user --env AEDE_MCP_CLI=/chemin/vers/bin/aede AEDE_MCP_DATA=/chemin/vers/donnees-du-catalogue --transport stdio aede -- /chemin/vers/bin/aede-mcp`. Mettez entre guillemets chaque argument contenant des espaces. Ajoutez `AEDE_MCP_PHEMIOS` à l’environnement pour contrôler l’App ouverte, comme décrit plus haut. Les autres clients locaux utilisent le même exécutable et les mêmes variables dans leur propre format de configuration.

Les tests de protocole couvrent la découverte et l’appel d’outils en `2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25` et les requêtes à métadonnées `2026-07-28`. La fermeture de stdin et les signaux Unix SIGINT/SIGTERM arrêtent les tâches CLI possédées. Cela ne constitue pas une validation de chaque client réel ; confirmations, délais et règles d’entreprise restent propres au client. Un connecteur Web acceptant seulement une URL distante ne peut pas lancer directement ce programme local. `AEDE_MCP_URL` désigne l’API Aède en amont, pas une URL de transport MCP publique.

Voir la [configuration MCP de Claude Code](https://code.claude.com/docs/en/mcp) et le [guide MCP local](https://modelcontextprotocol.io/docs/2026-07-28/develop/connect-local-servers).

## Accès restreint

Dans un autre client stdio local, indiquez l’exécutable comme commande et les mêmes variables `AEDE_MCP_CLI`/`AEDE_MCP_DATA`. L’exemple JSON de la page [Profils et droits](../server/mcp.md) décrit ces valeurs ; la structure qui les entoure dépend du client.

Pour un accès supervisé ou en lecture seule, choisissez plutôt le profil HTTP avec `AEDE_MCP_URL` et `AEDE_MCP_TOKEN_FILE`. Ses trois outils de consultation ne permettent ni commandes CLI, ni lecture native, ni modifications. Ne mélangez pas les deux profils.
