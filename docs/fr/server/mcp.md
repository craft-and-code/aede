# Compagnon MCP

L’exécutable optionnel `aede-mcp` permet à un client du Model Context Protocol d’interroger une bibliothèque locale. Il utilise l’API HTTP d’Aède et les droits du compte configuré dans le client.

## Ce qu’on peut demander

- **Rechercher dans le catalogue** un artiste, un album ou une piste, y compris une édition précise.
- **Consulter la couverture des crédits** pour trouver les éditions ou enregistrements dont l’identifiant manque ou dont l’enrichissement reste à faire.
- **Comparer deux éditions locales** et voir comment Aède aligne leurs pistes.

Le compagnon propose des opérations de lecture du catalogue. Il ne lance pas de musique, ne modifie pas les données, ne gère pas les comptes et ne lit pas les journaux de Phémios.

## Connecter un client sur la même machine

1. Démarrez le [serveur HTTP local d’Aède](start.md) et relevez son port.
2. Récupérez un [jeton de session](accounts.md) pour un compte dédié sans droits d’administration. Un compte auditeur suffit. Enregistrez uniquement le jeton dans un fichier accessible à votre compte. Sur macOS et Linux, utilisez les permissions `0600`.
3. Configurez le client MCP pour qu’il lance `aede-mcp` (`aede-mcp.exe` sous Windows) en mode local **stdio**. Remplacez les chemins et le port dans cet exemple.

```json
{
  "command": "/chemin/vers/aede-mcp",
  "env": {
    "AEDE_MCP_URL": "http://127.0.0.1:8787",
    "AEDE_MCP_TOKEN_FILE": "/chemin/prive/aede-mcp.token"
  }
}
```

Le compagnon se connecte en HTTP à une adresse de boucle locale. L’exemple utilise le port HTTP local par défaut d’Aède. À l’expiration de la session, reconnectez le compte puis remplacez le jeton dans le fichier. Le compagnon respecte les droits et restrictions appliqués par Aède. Le client MCP peut transmettre les données récupérées au modèle configuré. Vérifiez ses réglages de confidentialité avant de connecter votre bibliothèque.

## Préparer une version

Le compagnon est un exécutable précompilé. Pour un essai sur votre machine, vous pouvez le déposer dans le dossier ignoré `dist/mcp/` du dépôt Aède. Les archives CLI peuvent inclure les binaires produits par les Actions d’un dépôt GitHub privé.

### Configurer les deux dépôts

1. Créez un dépôt GitHub privé pour le code du compagnon et son workflow. GitHub compile et teste le compagnon sur Apple Silicon, Linux x86‑64 et ARM64 (musl), et Windows x64. Un lancement manuel permet de vérifier les builds avant de créer un tag.
2. Dans le dépôt public Aède, ouvrez **Settings → Secrets and variables → Actions**. Créez la variable `AEDE_MCP_REPOSITORY` avec le nom `propriétaire/dépôt` du dépôt privé. Ajoutez un jeton GitHub à accès limité à ce seul dépôt, avec la permission **Contents: Read-only**, dans le secret `AEDE_MCP_READ_TOKEN`.
3. Poussez d’abord le tag prévu pour Aède dans le dépôt privé. Attendez que son workflow crée la release privée avec les binaires, les sommes SHA-256 et les notices de licence. Poussez ensuite le même tag dans Aède. Son workflow récupère les fichiers de chaque cible, vérifie la somme de l’exécutable et l’ajoute à l’archive CLI correspondante.

Laissez `AEDE_MCP_TARGETS` vide pour inclure toutes les cibles. Une liste de cibles Rust séparées par des virgules permet de restreindre l’intégration, par exemple à `aarch64-apple-darwin` pour Apple Silicon. Le binaire s’appelle `aede-mcp-<cible>` avec l’extension `.exe` sous Windows. Les fichiers `.sha256` et `.LICENSES.txt` portent le même nom de base. Pour chaque cible activée, le build exige les trois fichiers. Une fois l’archive CLI d’Aède publiée, le binaire est téléchargeable. Son code source reste dans le dépôt privé séparé.
