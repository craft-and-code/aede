# Comptes, sessions et données privées

Les [clés OpenSubsonic](subsonic.md) persistantes se gèrent par CLI locale et authentifient uniquement `/rest` ; les routes natives gardent les sessions Bearer. Un changement de génération du compte, y compris les routes révoquant toutes ses sessions, retire aussi ses clés. Restaurer une sauvegarde contenant des comptes retire toutes les clés restaurées et change la génération globale ; une ancienne sauvegarde sans comptes conserve les identifiants et clés courants. Une simple déconnexion retire seulement sa session.

Initialiser les comptes avec [accounts](../cli/accounts.md). Sans magasin de comptes à la première lecture dans un nouveau processus HTTP local, les lectures du catalogue restent anonymes et l’administration locale utilise le secret facultatif `AEDE_ADMIN_TOKEN`. Dès que le processus a observé le magasin, chaque requête HTTP ou WebSocket `/api/v1` exige une session ou, en HTTP local, le jeton administratif. Un magasin ensuite absent ferme l’accès jusqu’à l’arrêt de ce processus ; redémarrer HTTP local sans magasin rétablit le mode de compatibilité anonyme. Des identifiants illisibles ou exposés ferment l’accès même à la première lecture. [HTTPS](remote.md) exige toujours des comptes et accepte seulement les sessions ; les routes administratives y exigent une session administrateur nominative.

Un `admin` gère les comptes et les tâches de l’installation. Un `user` lit et modifie uniquement ses propres données personnelles. Un `auditor` lit le catalogue partagé et emploie seulement `GET` ou `HEAD` sur ses propres données `/api/me/v1` ; toute modification personnelle, changement de mot de passe, administration ou tâche renvoie `403 forbidden`. Un auditeur peut toujours se connecter, consulter sa session et se déconnecter.

Voir le [contrôle parental](parental.md) pour la visibilité des artistes, les horaires, les budgets audio et le champ de session `parental_enabled`.

## Connexion et gestion d’une session

Les identifiants de connexion contiennent 1–64 lettres ou chiffres ASCII, points, tirets bas ou traits d’union, avec au moins une lettre ou un chiffre. Leur comparaison ignore la casse.

| Méthode et chemin | Corps | Résultat |
| --- | --- | --- |
| `POST /api/auth/v1/session` | `{"username":"alice","password":"…"}` | 200 `{token,token_type:"Bearer",expires_at,account}` |
| `GET /api/auth/v1/session` | Aucun | 200 métadonnées du compte |
| `DELETE /api/auth/v1/session` | Aucun | 204 ; révoquer cette session |
| `PUT /api/auth/v1/password` | `{"current_password":"…","new_password":"…"}` | 204 ; révoquer toutes les sessions de ce compte (`auditor` : 403) |

`expires_at` est l’expiration absolue en secondes Unix. Envoyer exactement un en-tête `Authorization: Bearer <token>` ensuite. Ni paramètre d’URL, cookie ou jeton administratif pour `/api/auth/v1` et `/api/me/v1`. Ne jamais placer de secret dans une URL, argument, journal ou stockage local du navigateur. Un fichier JSON protégé peut fournir le corps de connexion avec `curl --data-binary @/private/path/login.json` ; protéger aussi la sortie contenant le jeton. Cette API vise les clients locaux explicites ; aucune page de connexion ni session par cookie actuellement.

Le schéma Bearer ignore la casse ASCII et accepte un ou plusieurs espaces ASCII avant le jeton. Les réponses `401 unauthorized` des ressources protégées incluent `WWW-Authenticate: Bearer realm="aede"`. L’échange JSON `POST /api/auth/v1/session` et les erreurs de mot de passe `401 invalid_credentials` ne portent pas ce challenge Bearer.

Les jetons contiennent 256 bits provenant du générateur aléatoire système et restent en mémoire du processus. Ils expirent après 12 heures ou 30 minutes sans requête authentifiée du client. Les notifications serveur ne prolongent pas l’activité. Déconnexion, redémarrage, changement de mot de passe/rôle/nom/état et révocation invalident les sessions ; restaurer les identifiants renouvelle l’époque du magasin. Les WebSockets vérifient la session avant envoi et chaque seconde, puis ferment les sessions invalides. Maximum 256 sessions et huit par compte ; une neuvième remplace la plus ancienne de ce compte. Capacité globale atteinte : `429 session_limit`.

Deux travailleurs bornés vérifient les mots de passe. Limites : cinq tentatives par identifiant et 100 au total par minute, réussites incluses ; `429 login_limited` inclut `Retry-After: 60`. Identifiant inconnu, compte désactivé et mauvais mot de passe donnent le même `401 invalid_credentials`. Authentification occupée : `503 authentication_busy` ; identifiants illisibles : `503 accounts_unavailable`. Les corps gardent la limite de 16 Kio et le délai d’une seconde, exigent un objet JSON et refusent champs/paramètres inconnus. Les réponses portent `Cache-Control: no-store`.

Les lectures du magasin de comptes disposent d’un budget distinct de huit travailleurs simultanés. Les requêtes HTTP, y compris l’ouverture du WebSocket de lecture, attendent jusqu’à deux secondes leur admission lors d’une rafale courte (par exemple le chargement des pochettes), puis renvoient `503 authentication_busy` si aucune place ne se libère. Ce délai borne l’attente d’un travailleur, pas les accès au disque après admission. L’annulation retire une requête en attente et l’arrêt du serveur est prioritaire. Les identifiants courants sont chargés après l’attente ; une révocation reste donc effective.

## Ses annotations, historiques et collections

Employer les [routes personnelles](personal.md) avec `/api/me/v1` au lieu de `/api/admin/v1`. Sélecteurs, corps, pagination et réponses restent identiques. Le serveur déduit le propriétaire depuis la session ; aucune requête ne peut le choisir. Cela inclut compteurs d’écoute et contenu des collections. Un `user` ou un `admin` peut employer toutes les méthodes listées pour ce propriétaire. Un `auditor` peut employer seulement `GET` et `HEAD` ; les modifications renvoient `403 forbidden`. Deux travailleurs bloquants partagés avec les listes/détails du catalogue, la navigation et l’inspection bornent les opérations personnelles ; saturation des travailleurs : `503 personal_busy`, contention du verrou d’écriture : `409 store_busy`. Chaque opération utilise catalogue et données personnelles actuels sous le verrou, puis revérifie la session avant lecture ou modification.

| Route | Méthodes |
| --- | --- |
| `/api/me/v1/annotation` | GET/HEAD/PUT par `ref` |
| `/api/me/v1/history` | GET/HEAD événements paginés ; POST une écoute |
| `/api/me/v1/collection` | GET/HEAD/PUT/DELETE par `name` |
| `/api/me/v1/collections` | GET/HEAD collections paginées |
| `/api/me/v1/playback` | GET avec passage en WebSocket ; [contrat audio](playback.md), user/admin seulement |

Les routes transitoires `/api/admin/v1/{annotation,history,collection,collections}` visent uniquement `local`. Elles acceptent le jeton administratif de confiance de l’installation ou une session administrateur dont le propriétaire est `local` (le premier administrateur). Un autre administrateur reçoit `403 forbidden` sur ces routes personnelles et doit employer `/api/me/v1` pour ses propres données. Son administration des comptes et des tâches de l’installation reste disponible. La CLI reste une interface de confiance du propriétaire système et conserve sa portée locale.

## Administration des comptes

En HTTP local, les administrateurs peuvent lancer les [tâches de l’installation](jobs.md) et gérer les comptes ; un `user` ou un `auditor` reçoit `403 forbidden` sur l’administration. HTTPS exige une session administrateur nominative pour ces routes ; le jeton historique reste indisponible. Un administrateur actif doit toujours rester. Employer une session administrateur ou le jeton administratif historique facultatif :

| Méthode et chemin | Corps | Résultat |
| --- | --- | --- |
| `GET /api/admin/v1/accounts` | Aucun | 200 tableau de métadonnées |
| `POST /api/admin/v1/accounts` | `{username,password,role}` ; rôle `admin`, `user` ou `auditor` | 201 métadonnées du nouveau compte |
| `GET /api/admin/v1/accounts/{username}` | Aucun | 200 métadonnées |
| `PATCH /api/admin/v1/accounts/{username}` | Au moins un champ parmi `username,role,enabled,password`, `expected_owner` facultatif | 200 métadonnées modifiées ; sessions concernées révoquées |
| `DELETE /api/admin/v1/accounts/{username}` | `{expected_owner}` correspondant à l’identifiant stable du compte | 204 supprime les identifiants et clés clients, en conservant les documents privés |
| `DELETE /api/admin/v1/accounts/{username}/sessions` | Aucun | 204 ; révoquer toutes les sessions de ce compte |

La capacité `account_deletion_v1` annonce la suppression explicite. Un propriétaire différent renvoie 409. Pour supprimer son propre compte, l’administrateur doit se connecter avec un autre compte. Le dernier administrateur actif et les administrateurs qui supervisent encore des comptes sont protégés. Le responsable conserve le contrôle exclusif des comptes verrouillés. La suppression des identifiants invalide les accès existants et conserve les annotations, historiques, collections et autres originaux privés sous leur propriétaire initial. Un compte recréé avec le même nom reçoit un nouvel identifiant et ne récupère pas ces documents.

La capacité `account_promotion_v1` annonce la promotion confirmée avec suppression de toutes les restrictions parentales. Après confirmation explicite, un administrateur nominatif envoie PATCH `{expected_owner,role:"admin",clear_parental:true,expected_parental_revision}` avec le propriétaire et la révision obtenus par GET des règles du compte. Un propriétaire différent ou une révision périmée produit 409. Le verrou exclusif du responsable reste respecté ; un jeton d’installation anonyme ne peut pas effectuer cette opération. Le rôle et la remise à zéro sont publiés ensemble, révoquant sessions et clés clients tout en conservant identité, mot de passe et données privées. Les contenus et menus masqués, horaires, quotas et règles radio/podcast sont effacés. Une rétrogradation ultérieure ne réactive pas ces anciennes règles. Un simple PATCH du rôle refuse toujours la promotion d’un compte supervisé ; le drapeau et la révision ne sont admis qu’ensemble avec le propriétaire attendu et le rôle `admin`.

Champs publics : `id,username,role,enabled,created_at,updated_at`, sans vérificateur, génération de session ni secret. PATCH refuse null, champs inconnus et modifications invalides sans publication partielle. Opération invalide : `400 account_refused` ; compte absent : `404 account_not_found`. Initialisation et récupération restent dans la CLI locale ; aucune inscription publique ou récupération par e-mail. La [conception des comptes](../../design/accounts.md) décrit stockage privé et compatibilité des sauvegardes.
