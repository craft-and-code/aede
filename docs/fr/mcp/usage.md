# Commandes, lecture et dépannage

[Présentation et profils](../server/mcp.md) · [Installation](install.md)

## Demander une opération et vérifier son résultat

L’assistant identifie l’élément demandé avant d’agir. « Le troisième album » suppose un ordre explicite, habituellement la date de sortie ; Aède n’interprète pas silencieusement cette position comme un titre. Si plusieurs éditions correspondent, il faut une identité précise avant de modifier un favori ou de lancer une édition.

| Demande | Commande CLI existante transmise par `aede_command` |
| --- | --- |
| Statistiques de la bibliothèque | `{"arguments":["stats","--json"]}` |
| Discographie locale d’un artiste | `{"arguments":["artist","Artiste exemple","--all","--no-color"]}` |
| Inventaire complet des albums locaux | `{"arguments":["albums","--all","--json"]}` |
| Ajouter un album identifié aux favoris | `{"arguments":["love","album","Album exemple"]}` |
| Relire les favoris | `{"arguments":["favourites","--all","--json"]}` |
| Retirer explicitement ce favori | `{"arguments":["love","album","Album exemple","--remove"]}` |

Ces exemples décrivent des opérations, sans demander d’exécuter chaque ligne. Les annotations CLI appartiennent au propriétaire historique `local`, même si un autre compte est ouvert dans Phémios. Elles ne prennent pas l’identité d’un compte HTTP.

Les listes ordinaires sont paginées. Utilisez `--all` pour une réponse complète lorsque la commande le permet. `artist --json` exporte les pistes sélectionnées ; la fiche artiste en texte sépare discographie, participations et crédits sourcés. Une bibliothèque locale n’est pas une discographie mondiale complète. Les albums manquants proviennent des informations externes déjà conservées, dont le classement peut comporter des erreurs. Une consultation ordinaire ne contacte aucun fournisseur.

## Suivre une tâche

Après le numéro renvoyé par `aede_command`, interrogez `aede_job` avec `{"job":1}`, en remplaçant `1` par le véritable identifiant. Un appel d’outil réussi peut contenir une commande en échec : vérifiez `success`, `exit_code`, `stderr.text`, la fin des sorties et les erreurs d’entrée. Un lecteur natif reste normalement en cours d’exécution pendant la lecture.

`aede_stop` accepte uniquement une tâche créée par cette connexion. Son arrêt n’annule pas les annotations ou fichiers déjà enregistrés. Redémarrer la connexion MCP termine ses processus locaux et rend les anciens numéros de tâches inutilisables. Les tâches déléguées à un serveur indépendant ont leur propre cycle de vie, détaillé dans [la référence des profils](../server/mcp.md).

## La lecture appartient à un lecteur

`{"arguments":["play","Album exemple"]}` démarre le **lecteur CLI autonome d’Aède**, sur la sortie audio de l’ordinateur. Utiliser le dossier du catalogue de Phémios ne transforme pas ce processus en lecteur Phémios. Le bandeau, l’onde, la liste de lecture et les boutons pause/suivant de Phémios ne contrôlent pas ce processus distinct. Démarrer un autre lecteur peut superposer les deux sons. La CLI enregistre ses propres preuves d’écoute confirmées pour son propriétaire local ; un arrêt forcé peut empêcher l’enregistrement de sa dernière preuve.

Pour contrôler Phémios, une demande de lecture doit passer par son lecteur existant et son compte authentifié, sans démarrer une sortie CLI indépendante. La présence de la crate MCP ou l’utilisation du catalogue intégré ne suffit pas à établir ce relais. Une sortie CLI ne prouve donc ni la lecture dans Phémios, ni son état visuel, ni l’historique de son compte.

### Dans Phémios

Après [configuration du relais](install.md#piloter-phémios), utilisez `phemios_control` :

```json
{"action":"play","query":"Album exemple"}
```

```json
{"action":"pause"}
```

```json
{"action":"resume"}
```

```json
{"action":"next"}
```

```json
{"action":"status"}
```

Le résultat indique le lecteur `phemios`, le compte sélectionné et l’état constaté. La recherche d’album utilise Aède avec ce compte et refuse les ambiguïtés. Les boutons de Phémios et le MCP agissent sur le même lecteur ; aucune sortie audio supplémentaire n’est créée. L’historique suit les preuves réelles de lecture, pas le simple envoi d’une commande. `stop` arrête ce lecteur ; `aede_stop` reste réservé aux processus CLI et ne contrôle pas cette lecture. Une déconnexion MCP ne ferme pas le lecteur Phémios. Une commande peut être acceptée pendant que l’acteur termine sa transition ; relisez `status` pour confirmer la pause ou le passage de `connecting` à `playing`.

### Obtenir les références exactes en une recherche

Utilisez `phemios_application` avec `{"command":{"type":"search","kind":"albums","query":"Example","offset":0,"limit":20}}`. Les catégories sont `artists`, `albums`, `tracks`, `collections`, `works`, `recordings` et `release_groups`, selon les capacités du moteur. Le résultat donne la source et le compte sélectionnés, les références exactes non qualifiées, les titres, les détails, `total` et `next_offset`. Réutilisez une référence pour lire ou annoter un élément tant que le même compte et la même source restent sélectionnés ; ne construisez pas son identité à partir du titre ou du chemin d’un fichier.

Cela demande une recherche MCP puis l’action souhaitée, sans multiplier les appels d’aide CLI, l’inspection du catalogue et la construction manuelle des références. Chaque page contient au plus 50 éléments et peut être plus courte pour respecter la taille maximale de réponse. Suivez `next_offset` pour continuer. Cette lecture ne lance ni lecture audio ni enrichissement externe.

Le statut radio utilise son propre temps d’écoute, volume et diagnostic, sans durée finie ; les horloges podcast/vidéo sont en millisecondes. Pause interrompt aussi une radio ou un podcast en cours de connexion. MTV utilise ses commandes d’application dédiées ; le transport générique le refuse plutôt que de commander un album conservé en mémoire.

Une recherche de collection fournit également une référence `collection:…` et une `route` Phémios. Utilisez cette référence avec `phemios_control` pour la lire, avec `queue` pour l’ajouter à la file et avec `annotation` et `loved` pour la gérer dans les favoris.

### Préparer une validation de tags

Connectez un compte administrateur à Phémios et utilisez `phemios_application` avec `file_tags` pour ajouter des références exactes du catalogue, préparer des tags, consulter les images originales intégrées et demander `review`. Chaque lot est confirmé dans Phémios. Un administrateur secondaire entre le mot de passe du principal dans cette fenêtre pour chaque lot. Le compte principal confirme sans mot de passe. Consultez aussi les [commandes Phémios](https://craft-and-code.github.io/phemios/mcp/fr/commands.html) pour les ambiances et les visionneuses d’images originales.

## Dépannage

| Symptôme | Vérification |
| --- | --- |
| Aucun outil Aède | Chemin de l’exécutable, erreur de démarrage et profil choisi ; redémarrez MCP dans le client assistant. |
| Aucun album ou mauvaise bibliothèque | `AEDE_MCP_DATA` doit désigner les données du bon catalogue et son stockage JSON/SQLite sélectionné. |
| Anciennes commandes après compilation | Les exécutables configurés peuvent être une autre copie ; mettez-les à jour puis reconnectez le client. |
| `success: false` | Lisez l’erreur et l’aide de la commande. Toutes n’acceptent pas JSON ou toutes les options communes. |
| Lignes manquantes | Vérifiez pagination, troncature, couverture des sources et visibilité du compte avant de conclure à une absence. |
| Album ambigu | Utilisez la référence exacte proposée par Aède ; le titre seul ne suffit pas à choisir une édition. |
| Consultation de compte refusée | Vérifiez session HTTP, rôle, contrôle parental et permissions du fichier privé du jeton. |
| Du son sans contrôles dans Phémios | Un lecteur CLI autonome a été lancé ; arrêtez cette tâche plutôt que de démarrer une seconde sortie. |

## Portée des vérifications

Les tests du compagnon couvrent les arguments exacts, l’entrée texte finie, les sorties bornées/tronquées, les configurations invalides, les limites de tâches et leur arrêt. Le test stdio compare aussi les lectures/erreurs de la vraie CLI, scanne et sauvegarde un catalogue temporaire, vérifie le refus des sessions HTTP et le nettoyage après arrêt/déconnexion. Le son sur les enceintes, un autre système d’exploitation et le lecteur installé de Phémios nécessitent leurs propres essais.
