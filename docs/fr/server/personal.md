# Annotations, historique et collections personnels

Ces routes administratives exigent [l’authentification d’administration](administration.md) et visent `local`. Seuls le jeton de confiance de l’installation ou une session administrateur propriétaire de `local` peuvent les employer ; les autres sessions administrateur reçoivent `403 forbidden`. Les [sessions de comptes](accounts.md) emploient les mêmes opérations sous `/api/me/v1`, liées à leur propriétaire authentifié. Aucune requête ne choisit un autre propriétaire. Une session `auditor` peut employer seulement les formes `GET` et `HEAD` ; toute opération personnelle `PUT`, `POST` ou `DELETE` renvoie `403 forbidden`. Le catalogue sur disque et le [stockage personnel choisi](../cli/migrate-sqlite.md) sont lus sous le verrou du dossier. La consultation d’une annotation utilise un verrou partagé. Une modification garde le verrou exclusif jusqu’à la publication. Les références ambiguës et les comptes supervisés conservent la vérification sur le catalogue complet.

## GET /api/admin/v1/annotation

`ref` obligatoire, désignant une entité actuelle ; sans corps ni pagination.

```sh
curl --get 'http://127.0.0.1:8787/api/admin/v1/annotation' \
  --data-urlencode 'ref=artist:REFERENCE_FROM_RESPONSE' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Remplacez le jeton illustratif par une vraie référence. Renvoie HTTP 200 `{reference,annotation}`. Annotation vaut null sans valeur personnelle ; sinon ses champs sont `reference,loved,rating,note,tags,created_at,updated_at`. Les dates sont en secondes Unix ; rating/note absents sont null et tags est un tableau. Les lectures publiques `/artist` ou `/track` n’exposent jamais ces valeurs privées. Référence invalide : 400 ; entité valide absente : 404.

Les références alternatives acceptées (anciens dossiers de CD, références locales d’enregistrement après identification et MBID d’artiste non ambigus) désignent l’entité canonique actuelle. Lectures et écritures renvoient sa `reference` canonique et partagent une seule annotation par propriétaire. La réconciliation reconnaît aussi les anciens alias MBID d’artiste non ambigus ; un enregistrement personnel déjà présent et en conflit est conservé sans être écrasé.

### HEAD /api/admin/v1/annotation

Même validation de secret/référence/verrou sans corps d’annotation.

## PUT /api/admin/v1/annotation

Sélecteur `ref` obligatoire dans l’URL ; patch JSON avec au moins l’un de ces champs :

| Champ | Valeur acceptée | Sens |
| --- | --- | --- |
| `loved` | booléen true/false | Ajoute/retire le favori ; null invalide. |
| `rating` | entier 1–5 ou null | Étoiles ; null retire la note. |
| `note` | texte non réduit à des espaces, ou null | Note Markdown personnelle ; null la retire. C’est du texte stocké, pas du HTML exécutable. |
| `tags` | tableau de textes ou null | Remplace **tous** les tags ; null/tableau vide efface. Au plus 100 tags uniques non vides de 256 octets chacun, sans NUL ; doublons refusés. |

Un champ absent reste inchangé. `{}` est refusé. Les tags de réponse sont triés. Sans favori/étoiles/note/tag restants, l’annotation est supprimée plutôt que conservée vide. Aucun tag/fichier audio ne change.

Une mutation dont le nettoyage supprimerait une première annotation vide et réexposerait une autre annotation non vide conservée pour le même propriétaire et la même référence exacte est refusée avant sauvegarde avec `409 annotation_changed`. Les enregistrements restent intacts et l’annotation suivante n’est pas réexposée. Le message ne révèle ni propriétaire, ni référence, ni note. Les vides isolés et les groupes de doublons entièrement vides restent supprimés normalement.

Utilisez un client séparant paramètres d’URL et corps JSON. Avec curl, placez la référence déjà encodée pour URL dans `AEDE_REF_URL`, puis :

```sh
curl -X PUT "http://127.0.0.1:8787/api/admin/v1/annotation?ref=$AEDE_REF_URL" \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' -d '{"loved":true,"rating":5}'
```

Copiez la référence d’une réponse précédente et encodez-la avant de définir cette variable. Ne combinez pas `--get` avec le corps JSON d’une mise à jour : curl pourrait déplacer le corps dans l’URL. Renvoie HTTP 200 avec le `{reference,annotation}` résultant. Types incorrects/champs inconnus : `invalid_body` ; plages invalides, loved null, note vide ou tags invalides : `invalid_parameters`. Les conflits/erreurs de stockage ci-dessous interviennent avant sauvegarde.

## GET /api/me/v1/annotations

Liste les annotations visibles du compte connecté par référence exacte, avec `offset` et `limit` (maximum 200). Chaque page contient `annotation_revision`, une empreinte opaque de la sélection visible entière et de ses valeurs. En réunissant plusieurs pages, le client vérifie que cette révision, le total et la date du scan concordent avant d’afficher la sélection complète. Les anciens serveurs omettent cette empreinte.

Pour d’anciens doublons exacts, la première annotation conservée fait foi, comme dans la lecture singulière. Les alias conflictuels d’artiste ou d’édition restent stockés sans créer de cartes séparées ni remplacer l’annotation canonique.

## GET /api/admin/v1/history

Paramètres : `offset`, `limit`, sans corps. Liste les événements récents du plus récent au plus ancien.

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/history?limit=20' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 200 et une page de `track,at,ms_played,completed,play_count,last_played`. Dates at/last_played en secondes Unix ; durée en millisecondes. Les compteurs sont les totaux historiques du propriétaire par piste, pas ceux de cette page. Chaque propriétaire conserve ses 500 événements natifs les plus récents ; les écoutes d’un autre propriétaire ne les suppriment pas. Tri par date ; dates égales distinctes, avec dernier événement reçu en premier. Les compteurs survivent à la sortie d’anciens événements du journal de ce propriétaire. La projection `tracks` conserve la référence de l’édition et associe les crédits principaux de la piste à leurs références d’artiste. Lorsque ces crédits manquent, elle utilise l’artiste de l’édition s’il est connu.

Avec SQLite, une page d’historique ordinaire prend un verrou de lecture partagé et vérifie les références exactes des sources. Les comptes supervisés et les anciennes écoutes qui pourraient être réassociées utilisent le catalogue complet pour conserver les règles de visibilité et de correspondance.

La page contient aussi un tableau `tracks` qui associe `track`, `title` et la référence de l’album (`release`, ou null) à chaque piste distincte disponible sur la page. Les écoutes de pistes devenues indisponibles restent dans `items`, sans entrée correspondante dans `tracks`. Les clients peuvent utiliser cette projection sans demander chaque fiche Piste séparément.

### HEAD /api/admin/v1/history

Même validation authentifiée de page/verrou sans historique JSON.

## POST /api/admin/v1/history

Aucun paramètre. JSON : `track` obligatoire (référence actuelle de piste), `ms_played` obligatoire (entier non signé, maximum 24 heures = 86400000), `completed` obligatoire (booléen), `at` facultatif (secondes Unix, heure serveur par défaut, au plus un jour dans le futur).

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/history' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"track":"track:REFERENCE_FROM_RESPONSE","ms_played":180000,"completed":true}'
```

Remplacez la référence illustrative. Renvoie HTTP 201 avec l’événement et son compte total actualisé. La route **enregistre ce que le client déclare** ; elle ne joue pas la musique et ne vérifie pas l’écoute. Chaque POST accepté incrémente le compteur, même pour une date trop ancienne pour le journal récent. Il n’est pas idempotent : répéter une soumission perdue peut compter deux fois. Mauvais type/référence : 400 ; piste absente : 404 ; durée/date hors limites : 400. Aucune diffusion audio ne se cache derrière cette route.

## GET /api/admin/v1/collection

`name` non vide obligatoire ; sans corps ni pagination. Comparaison sans distinction de casse/accents.

```sh
curl --get 'http://127.0.0.1:8787/api/admin/v1/collection' \
  --data-urlencode 'name=Favoris' -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 200 `{name,expression,created_at,updated_at}` ; dates en secondes Unix. C’est l’**expression** enregistrée, pas sa liste actuelle de pistes. Nom inconnu : `404 collection_not_found`.

### HEAD /api/admin/v1/collection

Même validation de nom/jeton/statut, sans corps.

## PUT /api/admin/v1/collection

`name` obligatoire (1–256 octets) ; JSON `{expression:"…"}` avec expression non vide de 1–2048 octets. Sa grammaire est validée avant sauvegarde. Un nom normalisé existant est remplacé, un nouveau créé. La collection intelligente évolue avec bibliothèque/valeurs personnelles, contrairement à une playlist statique.

```sh
curl -X PUT 'http://127.0.0.1:8787/api/admin/v1/collection?name=Favoris' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' -d '{"expression":"loved"}'
```

Renvoie HTTP 200 `{name,expression,created_at,updated_at}`. Expression/taille invalides : `400 invalid_parameters` ; nom invalide : `invalid_query` ; champ/type JSON : `invalid_body`. Les clauses personnelles peuvent figurer dans l’expression de ce propriétaire ; `/query` public les refuse toujours. La sauvegarde n’exporte pas de M3U et ne lance pas la lecture.

## DELETE /api/admin/v1/collection

`name` obligatoire, sans corps. Supprime explicitement la collection, en conservant musique et annotations.

```sh
curl -X DELETE 'http://127.0.0.1:8787/api/admin/v1/collection?name=Favoris' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 204 sans corps. Collection absente : `404 collection_not_found`. C’est une suppression effective, pas une prévisualisation.

## GET /api/admin/v1/collections

Seulement `offset`, `limit` et `directory` facultatif, sans corps. La route authentifiée `/api/me/v1/collections` accepte les mêmes paramètres pour le compte courant.

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/collections?limit=20' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 200 et une page de résumés incluant `{name,expression,created_at,updated_at}`. Par défaut, les règles de la page demandée sont évaluées pour calculer la durée, les compteurs et les aperçus. Avec la capacité `collection_directory_v1`, `directory=true` renvoie uniquement l’identifiant stable `id` et le `name` canonique. Ce mode ne calcule aucune règle musicale et ne charge pas le catalogue SQLite complet, même en présence de collections intelligentes. Une liste vide signifie qu’aucune collection n’est enregistrée. Les filtres inconnus sont refusés avec le statut 400.

La capacité `collection_kind_filter_v1` ajoute le paramètre facultatif `kind=smart|manual` aux listes de collections. Le filtre s’applique avant la pagination et le calcul des résumés.

Une page de favoris vide après filtrage et pagination conserve le total filtré sans charger le catalogue SQLite en mémoire. Les pages qui contiennent uniquement des collections manuelles se lisent sans consulter les sources externes conservées.

### HEAD /api/admin/v1/collections

Même validation authentifiée de pagination/stockage, sans JSON.

## Files client persistantes

Les clients Subsonic peuvent enregistrer explicitement une file ordonnée par compte immuable, distincte des profils PCM natifs, des playlists statiques et de l’historique d’écoute. Ses références suivent les règles communes de sauvegarde, de déplacement et de récupération explicite. Les publications personnelles utilisent le format 5 ; les formats 1 à 4 restent lisibles, mais les anciens moteurs ne lisent pas les nouvelles publications. Voir [la file client sauvegardée](subsonic.md#file-client-enregistrée) pour les limites et la compatibilité avec les anciennes versions.

## Erreurs communes et récupération

Toutes ces lectures/écritures prennent le verrou du dossier. Un autre rédacteur produit `409 store_busy` : réessayez après sa fin. Catalogue absent : `503 catalog_unavailable` ; catalogue illisible : `500 store_error` ; données personnelles corrompues/illisibles : `500 user_unavailable` ; échec de travail inattendu : `500 personal_failed`. Ces échecs de chargement/validation ne sauvegardent aucune donnée personnelle. Préservez fichiers abîmés et sauvegardes avant réparation plutôt que réinitialiser. Le [guide de sauvegarde](../../operating.md#backups-and-recovery) décrit la récupération.

Le journal natif `Play` et le journal séparé `Scrobble` de Subsonic conservent chacun au maximum 500 événements par propriétaire. Leur capacité globale indépendante est de 128 000 événements par journal (500 × la capacité de 256 comptes). L’entrée de `user.json` et sa représentation sérialisée indentée sont limitées à 64 Mio, échappements et espaces compris. Chargement/import et sauvegarde refusent une borne dépassée ; ils ne réduisent pas les données d’un autre propriétaire et ne remplacent pas le fichier existant. Les échecs HTTP de chargement utilisent `user_unavailable`, ceux de publication `store_error`. Ces budgets concernent le stockage, pas la mémoire totale du processus : le document parsé, les valeurs du domaine et la représentation JSON occupent aussi de la mémoire. Aucun changement de format ni migration automatique ; les compteurs sont conservés et les événements déjà supprimés ne peuvent être reconstitués.

Les playlists statiques n’ont pas encore de route native `/api/me/v1`, mais l’[adaptateur Subsonic/OpenSubsonic](subsonic.md) lit et écrit des playlists privées ordonnées dans le même fichier personnel. Il sert également les pochettes JPEG/PNG cataloguées à côté des fichiers et les fichiers audio originaux, et enregistre les scrobbles déclarés séparément des événements `Play` : aucune durée écoutée ni fin de lecture n’est inventée. Les deux types alimentent les compteurs historiques par piste de leur propriétaire ; la page native d’historique liste uniquement les événements `Play`. Une déclaration temporaire de lecture en cours, privée à son propriétaire, n’ajoute ni compteur ni historique.

Les autres routes privées sont documentées ci-dessous. Les opérations administratives ont leurs contrats de [tâches](jobs.md) et d’[administration de la bibliothèque](library-tools.md). La disponibilité d’une commande CLI ne suffit pas à établir l’existence d’une route HTTP.

## Enregistrements M3U répétés

La liste M3U regroupe les anciens enregistrements uniquement si le compte, le nom exact et les références de pistes dans leur ordre sont identiques. Elle fournit l’identifiant du plus récent et le nombre `duplicates`. La date de création détermine l’élément le plus récent, y compris si un import ajoute d’anciens enregistrements à la fin de la liste. Un nouvel enregistrement identique réutilise ce même identifiant et recrée un export absent. La capacité `grouped_m3u_exports` annonce ce comportement.

La liste et le téléchargement des M3U privés partagent le verrou de lecture avec les autres lecteurs. Une écriture exclusive renvoie `409 store_busy`.

`GET /api/me/v1/m3u` accepte `offset`, `limit` et le paramètre facultatif `q`. La recherche utilise la normalisation existante, sans distinction de casse ni d’accents, sur les noms de tous les exports regroupés du compte authentifié, avant pagination. `q` ne doit pas être vide et reste limité à 2048 octets UTF-8. Une recherche composée uniquement de symboles ou de ponctuation les compare tels quels dans les noms privés et les chemins partagés. La capacité `library_m3u_files` annonce ce paramètre ; les clients qui parlent à un ancien serveur doivent l’omettre. Le sélecteur d’album `ref` appartient uniquement à `/api/me/v1/m3u-files` ; les requêtes GET/HEAD de résumés privés le refusent, même vide.

Pour les comptes sans contrôle parental, les résumés SQLite sans pochette utilisent les playlists enregistrées et la date du scan sans charger le catalogue complet. Une piste enregistrée introuvable ou ambiguë fait échouer le rendu M3U privé avec `409 playlist_changed`.

Les lectures explicites de sélection `GET /api/me/v1/m3u/{id}/playback` et `GET /api/me/v1/m3u-files/{id}/playback` suivent aussi l’[admission de lecture bornée](playback.md) : attente FIFO d’au plus deux secondes d’un travailleur réservé à la préparation audio, annulation de la demande en attente et vérification des droits courants avant publication. Elles ne lancent pas de lecture audio et ne réécrivent aucune liste.

La capacité facultative `m3u_artwork_v1` ajoute `artwork=true` aux deux routes de résumés. Ces pages sont limitées à 50 éléments (une limite supérieure donne `400 invalid_query`) ; sans cette option, la liste des fichiers reste fondée uniquement sur les métadonnées. Les lignes résolues ajoutent `artwork:{albums:["release:…",…],album_count:N}` : les quatre premières éditions distinctes au maximum, dans l’ordre des pistes, et leur nombre total. Une sélection partielle ou complète du même album utilise la même édition ; les répétitions ne multiplient pas les pochettes. Toutes les entrées doivent correspondre sans ambiguïté au catalogue partagé et avoir un album. Chemin inconnu, URL, ambiguïté, texte invalide, fichier inaccessible ou inspection facultative refusée laissent la pochette inconnue : aucune déduction à partir du nom ou du dossier. Les exports privés restent propres au compte authentifié. Aucun audio ni chemin déclaré par une entrée n’est ouvert, aucun contenu distant n’est téléchargé et aucune lecture ne démarre. La projection des pochettes réutilise le premier inventaire sans parcourir de nouveau les dossiers. Elle emploie le lecteur protégé et limite le contenu inspecté à 16 Mio et à trois secondes, indépendamment des limites de la découverte initiale. Une lecture bloquée par l’OS reste non interruptible. Un refus de projection conserve la liste et les vrais diagnostics de dossiers inaccessibles. Les vérifications de périmètre, alias, scan et session restent appliquées avant publication.

## Fichiers M3U présents dans les dossiers surveillés

Avec SQLite, la liste sans pochette et la lecture du contenu d’un M3U s’appuient sur les racines et les exclusions enregistrées sans remplir le cache du catalogue complet. La recherche du M3U d’un album par `ref` vérifie le fichier prévu par Aède sans parcourir le dossier ni ses sous-dossiers. Une playlist dépassant la limite individuelle de 8 Mio ne consomme pas le budget de lecture commun. Les autres playlists de la page peuvent toujours afficher leurs pochettes.

La capacité `library_m3u_files` annonce deux nouvelles routes authentifiées en lecture seule. Elles exposent des fichiers partagés de la bibliothèque, séparément des exports privés enregistrés ; aucun fichier n’est importé dans `user.json` ni réécrit. Toute session de compte, y compris un auditeur, peut les lire. Un jeton administratif seul n’autorise pas `/api/me/v1`.

Le sous-arbre de publication privé `data_dir/playlists` est toujours exclu implicitement de la liste et du détail des fichiers, indépendamment des exclusions configurées, même si un dossier surveillé englobe le dossier de données. Un identifiant de fichier calculé à partir du chemin ne contourne pas cette limite. Les résumés et téléchargements existants `/api/me/v1/m3u` continuent d’exposer uniquement les exports privés du compte authentifié.

Le champ additionnel `issues` contient au maximum 32 chemins concernés distincts, triés de façon déterministe : `path` (UTF-8 sans perte, jusqu’à 4096 octets, sinon null), `kind` (`root_unavailable` ou `path_unreadable`) et `reason` (`permission_denied` seulement si l’OS signale un refus de permission, sinon `unavailable`). Les compteurs globaux restent complets même si le détail est dédupliqué ou limité. Les chemins exclus ne sont jamais ajoutés au détail. Si le nom d’une entrée ne peut pas être obtenu, le dossier parent est indiqué. Un ancien moteur ne fournissant que les compteurs ne permet pas de déduire le chemin ni la cause.

| Route | Paramètres | Réponse |
| --- | --- | --- |
| `GET /api/me/v1/m3u-files` | `offset`, `limit`, `q` facultatif ; aucun corps | Page habituelle `{items,total,offset,limit,scanned_at}`, plus `unavailable_roots` et `unreadable_directories`. Éléments `{id,name,filename,path,track_count:null}`. |
| `GET /api/me/v1/m3u-files/{id}` | Aucun paramètre ni corps | `{id,name,filename,path,track_count,content}`. |

La pagination utilise 50 éléments par défaut et accepte 1 à 200. La recherche applique la même validation que les exports privés, correspond au chemin canonique complet, nom de fichier compris, et précède la pagination. Le tri suit les chemins canoniques, indépendamment de l’ordre d’énumération du système de fichiers. La découverte inclut chaque fichier régulier `.m3u` ou `.m3u8`, sans distinction de casse, même dans les dossiers sans audio catalogué. Les alias canoniques et les dossiers surveillés imbriqués sont dédupliqués. Les sous-arbres exclus et les symlinks enfants, fichiers ou dossiers, sont omis ; une racine surveillée peut elle-même être un alias canonique de dossier. Un chemin de playlist non UTF-8 ou dépassant 4096 octets UTF-8 produit une erreur explicite plutôt qu’une liste tronquée ou une conversion avec perte.

Sans `artwork=true`, la liste n’ouvre pas le contenu des playlists. Les fichiers invalides ou trop volumineux restent donc visibles et peuvent produire une erreur à la sélection. Le détail conserve exactement le texte UTF-8, BOM, CRLF, espaces et extension d’origine compris. Les deux rendus CLI partagés, M3U étendu et `playlist --simple`, sont acceptés. `track_count` compte les lignes d’entrée non vides et non commentées, répétitions et URL comprises ; il n’affirme pas qu’elles sont lisibles. Les chemins, directives et URL contenus dans la playlist ne déclenchent aucune résolution de fichiers, lecture audio ni requête réseau. Les contenus binaires ou caractères de contrôle autres que tabulation/CR/LF sont refusés. Les fichiers anciens dans un autre encodage sont listés mais leur lecture nécessite une conversion explicite par l’utilisateur, hors de cette API.

Si le nombre d’octets lus diffère de la taille du fichier ouvert, la lecture signale que la playlist a changé, même si le texte obtenu est en UTF-8 valide. Les retours chariot sont acceptés dans les fins de ligne CRLF. Un retour chariot isolé rend la playlist invalide.

Le parcours est limité à 10 000 playlists, 250 000 entrées du système de fichiers, une profondeur de 64 et une échéance coopérative de trois secondes. Une limite refuse la réponse plutôt que présenter un total partiel comme complet. Les racines absentes et les opérations/entrées de dossiers inaccessibles alimentent les deux compteurs de diagnostic ; une page réussie peut donc décrire explicitement le sous-ensemble accessible. Le détail est limité à 8 Mio d’entrée et 4096 lignes d’entrée ; le JSON sérialisé, échappements compris, à 16 Mio. Les inspections utilisent les emplacements de workers bornés existants et conservent leur emplacement après déconnexion du client. L’échéance ne peut pas interrompre un appel système déjà bloqué, notamment sur un système de fichiers réseau.

L’identité `m3u-file-` suivie de 64 caractères hexadécimaux minuscules est un sélecteur de chemin déterministe, pas un jeton d’autorisation. Le détail redécouvre son identité sous les racines et exclusions actuelles et refuse les identités ambiguës. Un déplacement ou renommage peut changer l’identité. La révocation de session et les racines/exclusions/version du scan sont revérifiées avant publication ; les alias de racines et les métadonnées du chemin/fichier sélectionné sont également contrôlés autour des lectures. Ces contrôles détectent les remplacements ordinaires et changements de périmètre sans constituer un confinement du système de fichiers par descripteurs : un échange hostile et concurrent de chemins/symlinks conserve des limites TOCTOU. Les vérifications Unix incluent le périphérique et l’inode ; les contrôles de taille/type/date offrent une détection plus faible sur les autres plateformes. Aucune garantie supérieure de course sur Windows n’est annoncée.

Une identité malformée ou un paramètre non pris en charge donne `400 invalid_query` ; un fichier absent des racines autorisées, `404 m3u_file_not_found` ; un remplacement/changement de périmètre détecté, `409 m3u_files_changed` ; une limite de parcours/contenu/entrées/réponse, `413 m3u_files_too_large` ; un chemin ou contenu non pris en charge, `422 m3u_path_invalid` / `m3u_text_invalid` ; une lecture indisponible ou une échéance atteinte, `503 m3u_file_unavailable` / `m3u_files_timeout`. Les erreurs existantes de saturation des workers personnels et de session s’appliquent également. Actualiser ou réessayer reste explicite ; aucune erreur ne réécrit les fichiers sources ou le stockage privé.

## Préférences de présentation et ambiances du compte

Une nouvelle requête contenant les mêmes valeurs retourne les préférences courantes sans réécrire le fichier personnel.

Une modification de préférences attend jusqu’à deux secondes si une autre écriture détient le verrou du stockage personnel. Si le verrou reste occupé, le serveur répond `409 store_busy` et le client peut réessayer.

Une modification de préférences refuse les clés JSON répétées à tous les niveaux, y compris dans les objets et tableaux imbriqués dans une valeur.

`GET /api/me/v1/preferences` n’accepte aucun corps et renvoie `{values:{clé:valeur-JSON}}` pour le compte authentifié. `PATCH` reçoit `{values:{...}}` et fusionne uniquement les clés fournies. Les clés commencent par `phemios.`, sont limitées à 128 caractères ASCII alphanumériques ou `._:-` ; chaque valeur JSON est limitée à 8192 octets. Un compte conserve au maximum 64 clés applicatives, dans une limite de 8192 préférences pour l’installation ; une modification contient 1 à 32 clés. Les préférences invalides, dupliquées ou trop nombreuses sont refusées avant de remplacer le fichier personnel. Les auditeurs ne peuvent que lire. Ces opérations ne nécessitent aucun catalogue scanné, revérifient le compte sous verrou et préservent les autres propriétaires et annotations. Un stockage corrompu est refusé. Le champ optionnel `client_preferences` de `user.json` reste compatible avec les anciens fichiers. La capacité `account_preferences` annonce le contrat ; aucun secret ni dossier d'installation n'y est enregistré.

`GET /api/me/v1/moods` renvoie `{moods:[{rule,count}],items,total,offset,scanned_at}`. `mood` sélectionne une règle ; la pagination personnelle est limitée à 200 éléments. `PUT` reçoit `{id,name,tags,genres}` pour créer ou modifier une règle privée. Au maximum 32 règles personnalisées, chacune avec 32 tags et 32 genres, sont conservées dans 8192 octets de JSON. Une règle inconnue en lecture, des critères vides ou invalides sont refusés.

En lecture, les sélecteurs passent uniquement par les paramètres de l’URL. Un corps de requête est refusé.

Le crate autonome `aede-moods`, indépendant du décodage, du réseau et du système de fichiers, sélectionne par tags et genres normalisés exacts. Une piste hérite de ses propres annotations, de celles de son album et de l'artiste principal de l'album ; les invités et les autres comptes restent exclus. Les liens de genres utilisent les mêmes cibles. Un tag personnel reconnu sur la piste prime sur ceux de l'album, puis de l'artiste principal. Le vocabulaire comprend les règles personnalisées et les suggestions modifiées par ce compte. Les tags sans rapport avec une ambiance ne bloquent pas les critères hérités. Lorsqu'un tag personnel reconnu existe, les genres ne sélectionnent pas une ambiance contradictoire ; sinon les genres exacts restent le recours. Chaque piste expose `{reason:{tag,genre,scope}}` et les champs de sélection de lecture habituels. `scope` vaut `track`, `album`, `artist` ou `genre`. Les résultats sont classés par précision de cette source avant pagination ; à source égale, l'ordre chronologique des albums et leurs positions de pistes est conservé. Cette priorité ne représente pas un score de confiance ou une émotion mesurée. Les règles sont conservées dans la préférence privée `phemios.moods`. Les suggestions initiales ne sont pas des émotions mesurées ; aucune lecture ne contacte un fournisseur ni ne lance une analyse. La capacité `mood_rules` annonce ces routes.

## Recherche avancée et listes ordonnées

`GET /api/me/v1/search` reçoit `expression` (8192 octets maximum), `offset` et `limit` (1 à 200). La recherche utilise la grammaire des collections avec les annotations du seul compte authentifié, sous le verrou du catalogue et du stockage personnel. Le résultat est une page de pistes légère. Un auditeur peut la consulter ; aucun paramètre ne choisit un autre compte. La capacité `advanced_search` annonce ce contrat. `bitdepth`, `channels` et `container` interrogent les propriétés déclarées des fichiers ; une valeur absente reste inconnue. `ref:=track:…` conserve l’identité d’une piste dans une collection.

`POST /api/me/v1/m3u` accepte aussi `{name,tracks:["track:…",…]}` au lieu de `release`. Un seul sélecteur est permis. La liste doit être non vide, contient au maximum 4096 occurrences et respecte la limite existante de 16 Kio du corps. L’ordre et les pistes répétées sont conservés. Une piste absente ou des sélecteurs mélangés sont refusés. La publication dans les dossiers musicaux exige toujours un album et un administrateur. La capacité `queue_m3u` annonce cette extension. Une collection conserve ses critères ou les identités choisies ; le M3U conserve également l’ordre et les répétitions.

`personal_selection_sort_v1` ajoute `sort=title`, `title-`, `annotation_created` et `annotation_created-` aux recherches par expression. Les dates proviennent de la première annotation de piste du compte ; les dates absentes restent à la fin. Les égalités suivent l’ordre du catalogue, même si la règle de navigation demande un ordre inversé. Sans tri explicite, la règle conserve son propre ordre. Un tri explicite ne peut pas accompagner un identifiant de collection sauvegardée.

Les moteurs récents renvoient `result_revision`, une chaîne opaque de 16 caractères hexadécimaux minuscules qui représente les références ordonnées de toutes les pistes sélectionnées. Comparez-la avec `scanned_at` avant de réunir des pages de la même recherche. Une annotation modifiée ou le remplacement d’une piste peut changer cette révision à date de catalogue et nombre de résultats identiques. Les moteurs plus anciens peuvent omettre `result_revision`.

La recherche avancée et la recherche globale peuvent s’exécuter en parallèle d’autres lectures. Une écriture qui détient le verrou exclusif renvoie `409 store_busy`.

## Trophées masqués

`GET /api/me/v1/achievements` présente la progression du compte courant. `POST` avec `{}` conserve les nouveaux déblocages ; `{ "advanced_search": true }` déclare une recherche avancée réussie côté client. Les auditeurs ne peuvent que lire. La capacité `private_achievements` annonce ce contrat. Les entrées verrouillées exposent uniquement un emplacement anonyme et une date nulle ; leurs définitions restent dans le moteur. Les dates de déblocage sont conservées, à partir des données privées disponibles, dont les écoutes terminées et confirmées. Les données internes réservées sont exclues de `/api/me/v1/preferences` et ne consomment pas ses 64 clés applicatives. Les projections GET/HEAD des succès n’exigent aucun emplacement libre de préférence. La persistance d’un nouvel enregistrement interne reste soumise à la limite partagée de 8192 préférences et à la taille maximale du stockage personnel. Une actualisation qui dépasse la taille ou le nombre maximal d’entrées de cet enregistrement est refusée en conservant l’état lisible. Un stockage illisible est conservé ; un échec de cette projection facultative ne peut pas refuser une annotation ou une écriture d’historique valide. Les comptes locaux et distants ont leur propre progression.


Les pages de collections comprennent aussi `duration_ms` lorsque toutes les pistes correspondant à la règle ont une durée connue. Le calcul utilise le propriétaire authentifié et le même catalogue verrouillé, uniquement pour la page demandée. Une durée inconnue, une ancienne règle invalide ou un dépassement arithmétique omet cette valeur ; une sélection vide connue vaut zéro. Aucun fichier source ni aucune annotation ne change.

### Caractéristiques audio des ambiances

La capacité `mood_audio_features` autorise `audio=true` sur les lectures d’ambiances. La réponse ajoute la couverture du cache audio, un jeton `selection_revision`, quatre sélections mesurées (tempo lent/rapide, centre spectral bas/élevé) et la proximité avec les exemples du compte courant. Les tags personnels priment ; sans au moins deux exemples utilisables sur des pistes ou albums, les genres restent utilisés. Les lectures ordinaires conservent leur réponse et leur sélection. La lecture du cache ne décode aucun fichier et n’appelle aucun fournisseur. Les mesures ne prouvent pas une émotion.

Un administrateur authentifié disposant de `mood_audio_extraction` peut appeler `POST /api/admin/v1/mood-features` avec `{force:false}`. La tâche `mood_features` rapporte `{phase,done,total,analyzed,reused,failed}` par les routes de suivi existantes. Une seule extraction est admise ; l’arrêt utilise la route d’annulation habituelle sans corps. Chaque fichier terminé est conservé et réutilisé après interruption. Cette route administrative exige une session administrateur nominative en HTTPS. Le premier profil prend en charge un catalogue de 16 384 fichiers au maximum.

`POST /api/me/v1/background-priority`, authentifié, reçoit `{client:<UUID>,active:<booléen>}` pour renouveler ou retirer une priorité audio de six secondes propre au compte. Elle protège notamment les lectures radio/podcast WebKit et les sorties externes. Huit priorités par compte et soixante-quatre au total sont admises ; une priorité expirée est retirée. Un compte ne peut pas retirer celle d’un autre compte. Les caractéristiques partagées ne contiennent aucun tag, aucune note ni règle privée. Un jeton `revision` incohérent pendant la pagination est refusé avec HTTP 409.

## Écoute privée des albums

`GET /api/me/v1/album-listening?offset=0&limit=200`, annoncé par `album_listening`, retourne `{total,offset,items:[{reference,completed}]}` pour les éditions du catalogue et le compte authentifié. La pagination est bornée. Aucun corps, sélecteur de propriétaire ou appel de modification n’est accepté ; un auditeur consulte uniquement ses propres états. La session capturée est revérifiée avant publication. Ces indicateurs ne figurent jamais dans les réponses ou caches publics du catalogue.

Avec `album_listening_completed_v1`, `completed_only=true` retourne uniquement les éditions dont l’écoute intégrale est confirmée. Le total porte sur ce sous-ensemble. Pour un compte ordinaire sur SQLite, Aède lit les pistes disposant d’une preuve d’écoute et vérifie tous les titres de chaque édition concernée, sans charger le catalogue entier.

Un album est terminé quand toutes ses pistes cataloguées possèdent une écoute `Play` complète pour ce compte. Plusieurs sessions peuvent contribuer. Les écoutes partielles, déplacements interrompant une visite et scrobbles sans durée ne suffisent pas. Les règles d’acquittement natives restent inchangées ; une déclaration explicite d’historique reste une déclaration du client, pas une vérification de sortie physique. Le champ facultatif `completed_count` conserve ces preuves au-delà des 500 événements récents, avec les règles existantes de sauvegarde, fusion et rattachement des références. Les anciennes données récupèrent seulement les écoutes complètes encore retenues ; les événements disparus ne sont pas inventés. Les compteurs explicites malformés ou contradictoires font refuser le fichier sans l’écraser.

La remise à zéro de l’historique de ce compte efface ses preuves ; les trophées déjà acquis restent acquis. Les commandes CLI `albums` et `album` affichent `◷` à côté d’une édition sans preuve d’écoute complète pour le propriétaire local habituel de leurs annotations. Les sélections et exports lisibles par une machine restent inchangés.

### Filtres dynamiques de pistes individuelles

La capacité additive `dynamic_browse_tracks` accepte une expression `browse-v1:` dont la vue `view` vaut `tracks`. Elle utilise `mode`, les bornes inclusives `years`, l’initiale du titre `alphabet`, `includeUnknownYear` et la recherche `query`. Le booléen optionnel `reverse` est réservé à cette vue ; il inverse la sélection complète avant pagination. Les critères de pays ou de genre sont refusés pour cette vue. Une piste sans album a une année d’album inconnue ; une piste retenue n’ajoute pas les autres titres de son album. La recherche couvre titres, artiste principal, clés et valeurs des tags locaux et noms/rôles crédités. Les collections peuvent conserver cette même expression pour le compte authentifié ; les futures pistes correspondantes les rejoignent. Les anciennes vues et règles enregistrées restent inchangées.


Dans les vues qui acceptent `countries`, la valeur `null` sélectionne les artistes dont l’origine est inconnue. Une chaîne vide ou composée uniquement d’espaces est refusée.

## Collections manuelles

La capacité `manual_collections_v1` ajoute les collections manuelles. Les vues indiquent `kind` (`smart` ou `manual`), `revision`, `can_restore_rule` et, pour le mode manuel, `member_count`. L'expression publique manuelle est vide : les clients utilisent l'identité immuable et sa révision, sans recopier le codec ni réévaluer l'ancienne règle.

Le `PUT /api/me/v1/collection?name=Soir` accepte `{ "kind": "manual", "create_only": true }`. Le PATCH par `id` accepte `action` (`freeze`, `automatic`, `add`, `remove`), la `revision` courante et, pour les ajouts/retraits, `references`. Figer conserve la règle d'origine ; la réactiver remplace les ajustements manuels après confirmation dans l'interface. Un album ajouté fournit ses pistes actuelles, sans ajouts automatiques futurs. Les références devenues indisponibles restent enregistrées et supprimables.

Le GET `/api/me/v1/collection/members` pagine les membres, y compris indisponibles. Le GET `/api/me/v1/search` accepte alternativement `collection_id` et `revision` pour sélectionner les pistes exactes. Les modifications sont atomiques, privées au propriétaire et refusées en cas de révision périmée (`409 collection_changed`). Limites : 4096 pistes, 512 Kio par définition, 4096 références par modification dont au plus 128 sélecteurs d’album. Ce PATCH accepte 512 Kio de JSON pour enregistrer une sélection résolue en une seule écriture ; les autres écritures personnelles conservent 16 Kio. Le sélecteur complet réutilise la résolution existante des artistes, albums, pistes, collections et M3U, sans lien dynamique entre collections. Voir le [contrat complet](../../server/personal.md) et l'[étude UX](../../design/manual-collections.md).


Les pistes enregistrées dans une collection manuelle restent accessibles via la recherche, même si le fichier des sources externes est indisponible.

La capacité `collection_rule_edit_v1` ajoute `freeze: true` au PUT avec une règle intelligente : le résultat et la règle d'origine sont enregistrés ensemble, sans collection intermédiaire. Une sélection vide reste vide ; un échec ne crée rien. Le PATCH par identité accepte aussi `{name, expression, revision}` pour modifier le nom et la règle en une seule écriture. Omettre `expression` conserve le contenu, y compris manuel. Modifier directement la règle d'une collection manuelle est refusé : il faut d'abord la réactiver explicitement. La révision couvre également le nom pour refuser les modifications périmées après un renommage.

Avant de figer une règle, Aède vérifie les noms du catalogue qu’elle emploie, y compris dans les exclusions et les critères de navigation ajoutés. Une règle valide sans résultat peut toujours donner une collection vide.


## Modification graphique des règles

`query_editor_v1` annonce `POST /api/me/v1/search/editor`. Un propriétaire authentifié courant, y compris un auditeur, transmet exactement `{ "expression": "genre:Jazz" }` ou `{ "document": { "version": 1, "root": … } }`, sans paramètres de requête. Cette opération en lecture seule utilise le parseur partagé du catalogue et ne modifie aucune collection. Elle renvoie `expression`, le `document` versionné, les `fields` canoniques avec leurs `operators`, et `browse_views`.

Les nœuds conservent les groupes `and`/`or`, l’exclusion `not`, les conditions `term` avec champ/opérateur et valeur textuelle (ou bornes low/high), ainsi que tous les filtres d’un nœud racine `browse`. Les durées numériques sont exprimées en secondes comme dans la grammaire. Le codec refuse le contenu manuel, les champs inconnus, versions non prises en charge, changements ambigus et règles de navigation imbriquées sans supprimer de conditions. Limites : 64 Kio, 256 conditions et 32 niveaux ; la règle compilée reste limitée à 8192 octets et les limites HTTP ordinaires s’appliquent. Le client met à jour la même collection avec le PATCH nom/règle lié à sa révision. Inspecter ou compiler ne crée, ne fige et ne remplace aucune collection.

Le codec de l’éditeur ne lit ni catalogue, ni conclusions, ni affirmations de sources, ni données utilisateur. Il reste disponible avant le premier scan et conserve le graphe SQLite non chargé, même si ces magasins indépendants sont illisibles. Les contrôles courants du compte et de la politique parentale restent applicables.

<a id="track-visibility-during-album-playback"></a>
## Masquage des pistes pendant la lecture d’un album

La capacité `album_track_visibility` annonce le champ privé `album_hidden` des annotations de piste et la route `GET /api/me/v1/presentation/playback`. Un champ faux peut être absent de la réponse. `PUT /api/me/v1/annotation?ref=track:...` accepte `{"album_hidden":true}` ou `false` ; `null` et les cibles autres que les pistes sont refusés. L’écriture exige un compte courant autorisé à modifier ses données. Les réponses restent privées, avec `Cache-Control: no-store`.

Avec `album_video_visibility_v1`, chaque vidéo fournit une `selection_key` stable. Une requête PUT sur l’annotation de l’édition accepte `video_exclusion` avec cette clé dans `id` et un booléen `hidden`. Chaque écriture modifie une seule exclusion pour le compte connecté. L’annotation renvoie les clés dans `excluded_videos` lorsque la liste contient des exclusions. L’identifiant de lecture continue de suivre la version du fichier.

La capacité additive `album_track_visibility_query` annonce `track.album_hidden:true` via la recherche privée paginée `GET /api/me/v1/search`. Le prédicat vise uniquement les pistes du compte courant, sans héritage d’album ou d’artiste. La valeur fausse, y compris un ancien champ absent, sélectionne les pistes incluses. La requête publique de catalogue refuse ce champ personnel. Réinclure utilise le même PUT d’annotation, sans second stockage des exclusions.

La sélection privée accepte `ref` (album, artiste, label ou piste explicite) et, pour la lecture d’une ligne d’album, `track` désignant une piste de cet album. Aède omet les pistes masquées en conservant leurs positions d’origine. Une piste choisie explicitement reste lisible. La création d’une liste M3U privée à partir d’un album suit la même règle ; les listes déjà enregistrées et les sélections explicites de pistes gardent leurs occurrences. La publication administrative des M3U dans les dossiers Album/Artiste applique les exclusions du compte qui la demande aux deux fichiers. Cocher ou décocher seul ne réécrit aucun M3U existant. Aucun fichier audio, tag ou résultat d’analyse n’est modifié.

La préparation explicite d’une lecture privée attend au plus deux secondes une écriture brève des données, après son admission bornée dans la capacité réservée à la préparation audio. Elle réutilise le verrou de l’historique et des profils DSP ; catalogue et données personnelles restent lus sous le même verrou. Le compte est revérifié avant le travail et après l’attente/lecture, ainsi que l’arrêt du serveur avant publication. Une attente épuisée renvoie `personal_busy` ; un stockage illisible conserve son erreur distincte et ses fichiers. Les mutations personnelles ordinaires gardent leurs conflits immédiats.

La capacité additive `album_disc_playback` permet le paramètre entier non signé `disc` sur cette même sélection privée d’album. Une valeur positive choisit le CD correspondant ; `0` choisit les numéros absents ou nuls. Un CD inexistant est refusé et la piste explicite éventuelle doit appartenir à ce CD. Ordre, positions d’origine, exclusions du compte et exception de lecture explicite sont conservés. Le client vérifie cette capacité avant de demander un CD à un ancien moteur, sans lancer silencieusement tout l’album.

<a id="library-folder-browser"></a>
## Navigation dans les dossiers de bibliothèque

Un répertoire de données configuré par un chemin relatif, comme `--data=./data`, conserve le même comportement de navigation et d’export des fichiers annexes que son chemin absolu. Les exclusions des données et playlists privées restent appliquées.

La capacité `library_folders_v1` annonce `GET /api/me/v1/folders` : racines surveillées, puis métadonnées des enfants avec `id` et pagination `cursor` liée à une révision. `id` avec `resolve=true` permet de demander explicitement le chemin courant pour la copie ou une action système locale validée séparément. Avec `library_track_location_v1`, `ref=PISTE` seul renvoie `{id,directory}` pour le fichier de cette piste, sans son chemin ; un fichier déplacé ou non monté renvoie `404 library_file_missing`. Les identifiants sont opaques ; ils ne constituent pas une autorisation.

Le navigateur affiche le type `audio` pour toutes les extensions prises en compte par le scan, y compris `.oga`, `.m4b` et `.aifc`. Il se fonde sur le nom pour l’affichage. La lecture par cette interface reste réservée aux pistes déjà indexées.

`POST /api/me/v1/folders/playback` reçoit `{ids:[...]}` et renvoie la sélection canonique `{items,scanned_at}` des pistes déjà indexées. Les dossiers sont développés dans l’ordre des noms de fichiers, sans doublons ; les pistes masquées sont omises lors du développement d’un dossier, mais restent lisibles par sélection explicite. Limites : 200 sélecteurs, 4096 pistes ; un dépassement refuse la sélection entière. Cette préparation explicite suit l’admission Play FIFO d’au plus deux secondes ; un arrêt ou une révocation pendant l’attente ne peut publier une sélection.

Aède applique les exclusions avant de vérifier l’existence des pistes lors de la lecture d’un dossier. Un chemin catalogué utilise la racine surveillée la plus précise, y compris un alias imbriqué déclaré comme racine. La préparation de la lecture d’un dossier ou d’une liste M3U privée utilise un verrou de lecture partagé.

Les liens symboliques enfants sont visibles mais ne sont jamais suivis. Les exclusions et tout le répertoire de données privées d’Aède restent inaccessibles. Les comptes supervisés ne disposent pas de ces routes. Une page contient au plus 200 entrées ; chaque répertoire est limité à 20 000 enfants et à un budget coopératif de trois secondes. Les lectures système bloquées ne peuvent pas être interrompues de force. Aède ne lance aucun logiciel système : Ouvrir et Afficher dans le système sont réservés à l’adaptateur natif local de Phémios. Voir le [contrat détaillé en anglais](../../server/personal.md#library-folder-browser).


Un dossier enfant dont la lecture est refusée porte `readable:false` dans la liste de son parent. Un refus ultérieur du système renvoie HTTP 403 avec le code `library_folder_denied`, distinct d’un échec d’authentification ou d’une indisponibilité temporaire.

### Contenu des fichiers de bibliothèque

La capacité `library_folder_content_v1` annonce `GET /api/me/v1/folders/content?id=SELECTEUR&offset=0`. La réponse `{id,name,size,revision,offset,bytes,nextOffset}` contient au plus 64 Kio d’octets d’origine. Les offsets suivants exigent la même `revision` ; un changement d’identité ou de métadonnées interrompt la lecture. Ce n’est pas une empreinte cryptographique du contenu. Un fichier vide a un tableau vide et nextOffset nul. Les racines autorisées, exclusions, données privées et restrictions des comptes supervisés sont identiques à celles du navigateur. Seuls les fichiers ordinaires sont lus, sans suivre de lien enfant. Sélectionner un fichier admissible avec l’aperçu activé demande son contenu ; la simple énumération ne le lit pas. Aucun texte n’est exécuté ni inséré comme HTML.

Les événements d’écoute peuvent exposer `position_ms`, la dernière position source consommée. Cette valeur comprend le point de départ après une reprise ou un déplacement et reste distincte de `ms_played`, la durée réellement écoutée. Une position absente dans les anciennes données reste inconnue ; elle n’est pas déduite de la durée écoutée.

## Statistiques personnelles de l’accueil

Pour un compte nommé sans aucune visite native, dont les compteurs prouvent zéro écoute et sans intervalle natif positif, les journées depuis sa création affichent zéro écoute enregistrée, y compris aujourd’hui. Les journées antérieures restent `not_started` ; les écoutes d’un autre compte ne contribuent jamais à ce résultat. Un ancien compte sans date de création conserve une couverture inconnue. Ce zéro concerne l’historique enregistré, également après un effacement explicite.

`GET /api/me/v1/home-statistics`, annoncé par `home_statistics_v1` et `home_statistics_v2`, fournit les classements privés des albums, pistes, artistes et genres, le dernier album, les albums terminés cumulativement, un résumé personnel et sept journées civiles. Le paramètre `timezone` accepte un fuseau IANA comme `Europe/Paris` et respecte les journées de 23 ou 25 heures ; `timezone_offset_minutes` reste le recours à décalage fixe. Les tailles des classements sont bornées et les paramètres inconnus sont refusés. Les visites de pistes ne sont pas présentées comme des écoutes intégrales d’albums ; les durées anciennes inconnues restent nulles ou identifiées comme minimum connu. Les nouveaux intervalles natifs conservés pendant 35 jours protègent la semaine contre l’éviction du journal récent de 500 visites. Le premier jour de collecte, les anciennes données et les fusions incertaines gardent une couverture explicite. Aucune durée complète depuis la création du compte n’est inventée. Voir [le contrat partagé des statistiques de l’accueil](../../design/home-statistics.md).

`POST /api/me/v1/external-listening` (`external_listening_v1`) reçoit les déclarations cumulatives de radio/podcast du compte authentifié, séparément de l’historique musical. Aucun propriétaire ne peut être choisi dans la requête et une relance ne recompte pas une durée déjà admise. Une relance sans nouvelle donnée laisse le fichier personnel intact. Un rapport arrivé en retard peut compléter les libellés manquants d’une visite conservée sans modifier sa durée. Le [contrat de mise à jour bornée](../../design/home-statistics.md#external-listening-update) précise le corps, les rôles, l’expiration et les limites de conservation.

Lorsque le serveur annonce `radio_history_v1`, `GET /api/me/v1/history?radio=true` inclut aussi les écoutes de radio, des plus récentes aux plus anciennes. Chaque écoute fournit la station, son identifiant de visite et jusqu’à 32 titres annoncés. Aède conserve jusqu’à 500 écoutes radio par compte. Effacer l’historique supprime ces visites et conserve les statistiques cumulées.

La capacité `podcast_history_v1` ajoute `podcast=true` au même historique. Le résultat regroupe les écoutes dont le titre d’épisode est connu par identifiant de flux haché, avec leur date la plus récente, la durée conservée et les titres distincts par ordre de dernière écoute. Le client transmet un seul titre d’épisode dans `broadcasts`. Une écoute conservée apparaît dès que le titre est connu. Les visites radio et les épisodes d’un même flux enregistrés à la même seconde apparaissent dans l’ordre inverse de leur inscription au journal. Si un compte supervisé bloque certains podcasts, la projection est masquée car les différentes formes d’une même URL ne peuvent pas être vérifiées à partir du hachage.

`video_history_v1` ajoute `video=true` à l’historique et accepte `kind: "video"` sur la route authentifiée des écoutes externes. Le client transmet l’identité SHA-256 de la vidéo et la durée cumulée de visionnage. Chaque lecture renvoie sous `video` son titre et un identifiant de visite opaque. Ces lectures restent privées au compte et sont exclues des totaux d’écoute audio. Elles sont masquées lorsqu’un compte supervisé a des restrictions sur les artistes. Avec `video_history_metadata_v1`, Phémios peut aussi transmettre le groupe et l’album. Aède renvoie ces deux libellés facultatifs sous `video`. Une nouvelle lecture peut compléter les anciennes entrées du même clip pour ce compte.

`GET /api/me/v1/radio-note?station=UUID` (`radio_note_v1`) renvoie `{"note":""}` si le compte authentifié n’a pas de note pour cette station Radio Browser. `PUT` sur la même route accepte `{"expected":"ancienne note","note":"nouvelle note"}`. Une note vide supprime l’entrée. Une modification concurrente incompatible renvoie `409 radio_note_changed` ; une relance dont le texte a déjà été enregistré est sans effet. La limite est de 2 000 caractères par note et 256 notes par compte. Les comptes en lecture seule ne peuvent pas écrire. Les notes sont incluses dans la sauvegarde du moteur. La route ne charge pas le catalogue et ne contacte pas Radio Browser.

La limite en caractères s’applique à la nouvelle note. Pour raccourcir ou effacer une ancienne note qui dépasse cette limite, il faut transmettre son texte exact dans `expected`.

## À écouter plus tard

`GET`/`POST /api/me/v1/listen-later` (`listen_later_v1`) partagent les sélections privées de pistes/albums et les albums principaux ou collaborations interprétées d’un artiste. Le corps `{reference,selected}` rend les relances idempotentes ; le propriétaire vient uniquement du compte et les auditeurs ne peuvent pas modifier la liste. Le retrait automatique exige toutes les portions audio depuis l’ajout, éventuellement sur plusieurs sessions, et une vraie fin de source acquittée. Les anciennes écoutes et les sauts ne remplissent pas les portions manquantes. Voir [le contrat du cœur](../../design/listen-later.md) pour la conservation, les limites et les changements de source.

Pour une piste délimitée par un CUE APE, les portions écoutées et l’achèvement sont liés aux positions de début et de fin. Les anciennes données sans ces positions sont exclues de la progression actuelle. Un lien répété dans le catalogue compte une seule fois pour la sélection d’un album ou d’un label.

Les classements `home_statistics_v2` acceptent tous 5, 10, 25, 50 et 100 résultats (20 reste compatible). `last_compilation` distingue la dernière compilation du dernier album hors compilation.


## Recherche globale et collections

Le paramètre `music` est réservé à `kind=all`. Le filtre `kind=collections` classe uniquement les noms des collections du compte authentifié et reste utilisable lorsque les sources musicales stockées sont illisibles.

Avec la capacité `global_search_spelling_v1`, le paramètre `approximate=true` autorise des suggestions si tous les groupes demandés sont vides avant pagination. La réponse conserve `q`, indique `approximate: true` et renvoie un objet `collection_expressions` vide. Chaque catégorie propose au maximum 50 noms d’artistes, titres d’albums ou titres de pistes proches. Les règles, les noms de collections et les identités musicales restent en recherche littérale.

`GET /api/me/v1/global-search` propose la recherche texte et accepte une règle Aède explicite sous la forme `q=browse-v1:{…}` ou `q=aede:<expression>` avec `kind=albums|tracks`. La capacité `global_search_browse_v1` signale cette extension. Une recherche texte renvoie les règles pour Tout, Albums, Artistes ou Pistes. Les noms, noms de tri et alias locaux des artistes restent recherchables à côté des noms d’affichage fournis par l’administrateur. La règle Artistes reprend les mêmes correspondances et tous les albums principaux de ces artistes. Tout combine les titres correspondants et les albums complets associés, sans doublonner les pistes. La règle reste liée au compte de la bibliothèque sélectionnée. Avec `music=true`, la règle Tout conserve également les résultats reconnus uniquement par une identité d’œuvre, d’enregistrement ou de groupe d’éditions (`result=music`). Les recherches de noms de collections ne proposent pas de règle musicale sans rapport avec leur contenu.

Les recherches individuelles d’œuvres, d’enregistrements et de groupes d’éditions renvoient aussi une règle opaque dans `collection_expressions.tracks`. Le moteur partagé développe les pistes locales liées aux identités trouvées, sur tous les résultats et indépendamment de la pagination. Les œuvres incluent leurs liens et mouvements explicitement fiables, les enregistrements leurs occurrences et les groupes leurs éditions locales. Les pochettes réutilisent une édition visible déjà liée ; aucune image ni donnée externe n’est téléchargée par la recherche. Voir le [modèle de recherche partagé](../../design/transverse-search.md).

La recherche d’œuvres regroupe les variantes de casse d’un même UUID MusicBrainz. Les titres provenant de sources fiables permettent de retrouver l’œuvre et l’ensemble de ses interprétations connues. Aède écarte les groupes d’éditions ambigus et les œuvres dont les éléments disponibles ne permettent pas d’ouvrir la fiche.

Les œuvres et œuvres parentes connues grâce à des sources fiables peuvent figurer dans les résultats sans interprétation locale. Elles ne fournissent ni pistes ni pochette d’édition lorsque le catalogue contient seulement l’observation, sans interprétation ni mouvement associé.

## Notes et étiquettes des relations

`GET /api/me/v1/relation-annotations?ref=ENTITÉ&offset=0` renvoie par pages de 50 les liens exacts de cette fiche et les annotations du compte connecté. Pour une piste, la page inclut aussi les liens de l’enregistrement correspondant. Chaque lien reprend l’identifiant stable de la CLI Aède. La capacité `relation_annotations_v1` signale cette API.

`PUT /api/me/v1/relation-annotations?ref=ENTITÉ&id=ID` compare `expected` au contenu enregistré avant d’appliquer `value`. Les deux objets contiennent `note` et `tags`. `{note:null,tags:[]}` représente une annotation absente ou supprimée. Un changement intervenu depuis la lecture renvoie 409. Les auditeurs disposent uniquement de la lecture. Aucun accès à un fournisseur externe n’est déclenché.

Un tag répété dans `expected` ou dans `value` renvoie `400 invalid_body`.

Le propriétaire d’un compte non supervisé peut omettre `ref` pour modifier ou supprimer une de ses annotations enregistrées par identifiant exact, y compris si le lien n’est plus disponible. Cette forme ne crée pas d’annotation.

`relation_annotation_index_v1` annonce le même GET sans `ref`. Il liste uniquement les annotations enregistrées du compte connecté, par modification la plus récente, avec `reference: null`. Chaque ligne indique avec `available` si le lien est encore disponible. En mode supervisé, les liens dont la visibilité ne peut pas être confirmée sont omis.

Si un même lien exact possède plusieurs annotations enregistrées, l’index et la fiche utilisent la première. Sa suppression renvoie 409 si elle ferait réapparaître un doublon conservé.

## Images des dossiers d’un artiste

`GET /api/me/v1/folders/artist-images?ref=ARTISTE` (`artist_folder_images_v1`) part des dossiers des éditions principales de l’artiste. Le dossier parent commun est utilisé s’il se trouve sous une racine surveillée et ne contient pas d’édition cataloguée d’un autre artiste. La réponse `{reference,entries,partial}` contient au plus 200 sélecteurs d’images. Les exclusions, les liens symboliques et les restrictions de compte suivent les règles de la vue Dossiers. Les images de plus de 8 Mio et les dossiers inaccessibles peuvent rendre la liste partielle. Seul le contenu des images sélectionnées est lu par l’API des dossiers.

Avec `listen_later_clear_v1`, la remise à zéro de la liste « À écouter plus tard » avec `{"clear":true}` ne charge pas le catalogue et reste disponible si le catalogue ou les conclusions sont illisibles. Les lectures indexées utilisent la réconciliation complète lorsque les exclusions de pistes du compte exigent une réassociation, en conservant les règles d’ambiguïté et de conflit. Les sélections en attente gardent leur identité exacte et ces lectures ne réécrivent pas les données personnelles.

Un album dont toutes les pistes sont décochées conserve son titre et sa sélection, avec zéro piste jouable. Quand le plafond de suivi est atteint, Aède peut libérer les plages des pistes sorties de l’édition pour suivre un nouveau titre. Les plages des pistes toujours présentes sont conservées.

## GET /api/me/v1/reattachments

La capacité `personal_reattachments_v1` expose uniquement les références personnelles orphelines et les décisions réversibles du compte authentifié. Paramètres : `view=waiting|history|candidates`, `offset` de 0 à 1 000 000 ; pages de 50 lignes au maximum. La recherche de candidats exige aussi `from` présent dans l’inventaire du compte et un `q` non vide (256 octets maximum). Aède réutilise sa recherche et limite les candidats au même type d’entité. Les comptes filtrés par artiste sont refusés : une référence orpheline ne permet pas de garantir la visibilité parentale.

Les listes et les aperçus lisent leur instantané sous un verrou partagé sans remplir le cache du catalogue SQLite du serveur.

## POST /api/me/v1/reattachments

Un compte autorisé à modifier ses données peut envoyer `{action:"preview",from,to}` ou `{action:"preview_undo",id}`. La réponse contient les références exactes, les nombres de données concernées et une `revision`. La confirmation explicite `{action:"apply",from,to,revision}` ou `{action:"undo",id,revision}` réutilise l’opération CLI/cœur existante sous verrou d’écriture. Une modification des données concernées renvoie 409 ; aucune destination incompatible n’est écrasée. L’annulation reste possible tant que les données correspondent à l’instantané conservé. Les autres comptes, les fichiers audio et les affirmations des fournisseurs sont préservés. Ces révisions sont des gardes de concurrence, pas des empreintes d’intégrité cryptographiques.

L’aperçu renvoie la référence canonique de la destination et lui associe la révision. Si un alias désigne ensuite une autre fiche, il faut un nouvel aperçu. L’aperçu d’annulation est lié à l’identifiant de la décision, même si les mêmes données ont été rattachées de nouveau.

## Inclure explicitement les pistes exclues dans un export

La capacité `m3u_track_visibility_override` annonce le booléen facultatif `include_hidden` de `POST /api/me/v1/m3u`. Par défaut, il vaut false : les exclusions du propriétaire restent appliquées. Un true explicite conserve toutes les pistes sélectionnées, y compris dans les M3U Album et Artiste publiés par un administrateur. Aucune annotation, règle de lecture ou ancienne playlist n’est modifiée. Null et les types incorrects sont refusés. Pour les copies d’originaux, la dérogation réutilise `omit_hidden: false` dans le plan et lors de la récupération de chaque original.

## Édition préférée pour la lecture

Si plusieurs préférences importées se contredisent, le sélecteur reste accessible : la réponse contient `preferred:null`, `conflict:true` et les choix `items`. Choisir une édition ou effacer explicitement la préférence répare ce groupe. La lecture implicite avec préférence reste refusée jusqu’à cette correction.

La capacité `preferred_album_editions` expose `GET /api/me/v1/preferred-edition?ref=release:…` : les éditions locales et la préférence du compte connecté. `PUT` sur cette même route exige `{"preferred":"release:…"}` ou `{"preferred":null}` pour réinitialiser. Le choix suit le groupe canonique et inclut les variantes CUE locales dont la correspondance est univoque. Le format audio peut être indiqué pour chaque édition. La projection privée de lecture accepte `preferred=true` pour lancer un album entier avec cette préférence, puis applique les exclusions de cette édition. Les pistes et CD explicites, collections, M3U et copies conservent l’édition demandée. Voir le [contrat de sélection](../../design/preferred-editions.md).

La capacité `preferred_edition_covers_v1` ajoute `GET /api/me/v1/preferred-edition-covers` : `{items:[{reference,preferred}]}` fournit les correspondances de pochettes du compte courant pour les groupes sans conflit. Aucun corps ni paramètre n’est accepté. La réponse exclut les correspondances vers soi-même et les éditions indisponibles, et reste bornée à 16 384 entrées et un budget conservateur de 16 Mio. Un compte supervisé ne reçoit que le graphe autorisé. Cette préférence d’affichage privée ne modifie ni les clés publiques des images propres à chaque édition ni les sélections audio explicites.

La liste des éditions indique le codec audio des pistes, y compris celles stockées dans une image disque. Avec SQLite, les correspondances de pochettes utilisent l’index des éditions pour les comptes non supervisés.


### Choix des fichiers M3U de bibliothèque

La capacité `library_m3u_scope` accepte `library_scope: "album" | "artist" | "both"` lors d’une publication en bibliothèque. Sans ce champ, le comportement historique conserve les deux dossiers. Le choix Artiste exige un dossier commun disponible. Les exclusions du compte restent appliquées dans chaque fichier ; leur inclusion explicite est indépendante. Seuls les fichiers choisis sont créés ou actualisés ; les autres M3U existants et les originaux audio sont conservés.

La playlist d’artiste écarte les dossiers d’albums catalogués, y compris ceux d’autres artistes, pour éviter de remplacer une playlist d’album.

La publication valide le plan complet des dossiers, la taille des fichiers et les destinations connues non régulières avant d’enregistrer la liste privée. Un dossier Artiste indisponible est donc refusé sans créer d’export privé. Chaque destination est encore vérifiée avant son écriture ; une panne indépendante du système de fichiers pendant une publication multiple ne constitue pas une transaction entre fichiers.


Les plans de copie originale acceptent `extras: "all"` (défaut `none`) avec la capacité `export_companions_v1`. Le planificateur partagé choisit les fichiers non audio voisins des pistes et un niveau de sous-dossiers, sans fichiers cachés, liens symboliques ni listes M3U/M3U8. Un client qui transfère en flux peut préparer un seul original à la fois, alors que la réécriture d’une liste demande la sélection complète. Chaque entrée `extras` porte `anchor`, `id`, `revision`, `bytes`, `components` et `key`. La lecture `/folders/content` vérifie la révision, les racines et exclusions actuelles, ainsi que l’exclusion du dossier privé du moteur. Le plan refuse plus de 2 048 fichiers annexes ; un fichier modifié impose un nouvel aperçu. Cette révision de métadonnées n’est pas une empreinte cryptographique.

La recherche de fichiers annexes ignore le dossier privé du moteur, y compris lorsqu’il se trouve à côté des pistes sélectionnées.

Un fichier annexe conserve son emplacement relatif au dossier de pistes sélectionné le plus proche, y compris lorsqu’un sous-dossier de livret est lui-même une racine surveillée. Les playlists ignorées ne réservent aucun nom de destination.


<a id="radio-snapshots-in-manual-collections"></a>

## Radios dans les collections manuelles

La capacité `manual_collection_radios_v1` admet un tableau optionnel `radios` dans le PATCH explicite d’ajout/retrait. Les instantanés publics (UUID Radio Browser, nom, pays, genres, codec, débit et logo éventuel) sont enregistrés avec les pistes sous le même contrôle de compte et de révision. Aucun flux ni identifiant secret n’est conservé. La limite commune reste 4096 membres et 512 Kio ; un nouvel ajout du même UUID est sans doublon. L’identité UUID ignore la casse ASCII. Un ajout équivalent et inchangé conserve la graphie enregistrée et la révision. Les anciens documents contenant plusieurs variantes restent lisibles sans fusion automatique ; ajouter cette identité ambiguë est refusé, tandis qu’un retrait explicite par instantané ou `radio:UUID` supprime toutes ses variantes conservées.

Les pages de membres ajoutent le champ `release` aux pistes pour leurs pochettes et un instantané `radio` aux stations. `kind=radio` filtre avant pagination. La recherche privée reste une projection musicale : une lecture mixte doit également lire les pages de radios avec la même révision. Les copies, les M3U et la lecture CLI d’une collection mixte sont refusés explicitement. La restauration des règles retire les ajouts manuels, radios comprises. Les anciens documents sans radio restent identiques ; un ancien moteur refuse le champ inconnu. Voir le [contrat complet](../../server/personal.md#radio-snapshots-in-manual-collections).

`kind=radio` lit les instantanés de stations indépendamment du catalogue. Pour un compte ordinaire sur SQLite, une page de membres musicaux lit uniquement les pistes demandées et leurs éditions. La vue des albums d’une collection manuelle lit ses références enregistrées. Les vues musicales des comptes supervisés utilisent le catalogue autorisé. Une piste indisponible reste visible dans la page des membres et peut être retirée explicitement.

La modification de membres explicites, la restauration d’une règle conservée et la vue des albums d’une collection manuelle restent disponibles quand les sources sont illisibles. Figer une règle intelligente utilise toujours les sources actuelles.


<a id="physical-collection"></a>

## Collection physique

Ces routes sont réservées au compte connecté ; aucun sélecteur de propriétaire ni alias administrateur n’est accepté. La capacité `physical_collection_v1` annonce cette interface. Les auditeurs peuvent lire ; les comptes supervisés reçoivent `403 physical_unavailable` tant qu’une politique de visibilité des objets n’est pas définie. Aucune bibliothèque numérique scannée n’est nécessaire pour la saisie manuelle.

### GET /api/me/v1/physical-items

Quand `q` se compose uniquement de symboles ou de ponctuation, la recherche les compare tels quels. Par exemple, `!!!` permet de rechercher cet artiste.

Sans `id`, renvoie `{items,total,offset,statistics}`. Filtres : recherche normalisée `q` (artiste, titre, emplacement, code-barres, étiquettes), `format`, `status` (dont `loaned`), `barcode` exact, `parent` exact. `offset` <= 50 000 ; `limit` de 1 à 100, 40 par défaut. Tri par modification décroissante puis ID stable. Les statistiques concernent toute la collection : copies, racines, prêts, contenus incomplets, objets estimés et valeurs en unités mineures séparées par devise. Seuls les objets racines possédés ou à vendre participent à la valeur : un coffret n’est pas additionné à ses composants. `id` seul renvoie `{item}` ou 404 ; les sélecteurs incompatibles sont refusés.

### POST /api/me/v1/physical-items

Aucun paramètre d’URL. Chaque action exige `id` (64 caractères hexadécimaux minuscules) et `expected` (révision actuelle, zéro à la création). Un conflit renvoie 409 `physical_invalid` ; une règle métier invalide renvoie 400. Réponse : `{item:Record}` ou `{item:null}` après suppression explicite.

- `save` : l’objet complet modifiable (`item`) comprend artiste/titre/format/édition, code-barres, année, label/référence catalogue/pays/matrice, emplacement, notes/étiquettes/statut/contenant, états indépendants, usure, acquisition, contenu attendu, particularités et liens MusicBrainz/Discogs/numérique, estimations et vente. Le titre doit être renseigné. Les montants utilisent `{minor,currency}` ; une valeur inconnue reste null. L’historique des prêts et les photos ne peuvent pas être injectés par cette action.
- `delete` : refuse les enfants et les prêts encore ouverts ; aucune suppression en cascade.
- `lend` : `loan` contient emprunteur, contact facultatif, dates ISO de début/retour prévu, `returned:null` et notes. Le moteur attribue un groupe commun au coffret et à ses composants actuels, sans prêts superposés.
- `return` : `date` ISO ; retourne l’objet et ses composants encore prêtés. Un retour individuel ne clôt le prêt du coffret qu’après tous les retours. Le retour de la racine acquitte explicitement tous les composants restants.
- `photo` : métadonnées `{id,kind,caption,extension}` et original `hex`. JPEG (`jpg`) ou PNG entièrement décodé, 6 Mio maximum, vingt photos par exemplaire. Le moteur copie des originaux immuables dans son stockage privé ; aucun chemin fourni par le client ni provenance de fournisseur falsifiée. Cette seule route accepte l’enveloppe de 12 Mio + 256 Kio.
- `primary_photo` : ID `photo` à placer en première image.
- `remove_photo` : retire la référence exacte ; l’original reste sur disque pour récupération.

Un enregistrement conserve propriétaire/ID immuables, révision, dates de création/modification, objet, prêts et photos. Les contenants appartiennent au même compte, sans cycle et sur seize niveaux maximum. Toute modification de composition liée à un prêt ouvert est refusée. Limites : 10 000 copies par compte et 50 000 au total. Les images, états et fichiers musicaux numériques ont des cycles de vie indépendants.

### GET /api/me/v1/physical-photo

Paramètres obligatoires `item` et `id` de photo ; `size` entre 1 et 1600, 400 par défaut. La référence doit appartenir à l’exemplaire du compte connecté. Renvoie une miniature `{hex,extension}`, sans chemin local ni URL publique. Une photo étrangère ou absente renvoie 404. Aucun corps HTTP.

### POST /api/me/v1/physical-identify

Corps `{barcode}`, aucun paramètre d’URL. Contrôle de clé EAN-8/UPC-A/EAN-13/GTIN-14 ; les zéros initiaux restent du texte. Renvoie au maximum 25 éditions MusicBrainz correspondantes dans `{barcode,candidates}`, avec identité, titre/artiste/date/pays/label/référence/formats et URL de provenance. Le choix est explicite : aucun remplacement automatique d’une édition ou d’un exemplaire. L’échec réseau laisse la saisie manuelle disponible.

### POST /api/me/v1/physical-cover

Corps `{id,expected}`. Télécharge explicitement la pochette de l’édition MusicBrainz confirmée via Cover Art Archive. Si l’image de cette édition manque (HTTP 404 uniquement), le groupe MusicBrainz peut fournir une illustration explicitement signalée comme générique, avec pressage à vérifier. Une autre erreur fournisseur ne déclenche pas de substitution. Le moteur contrôle les pixels et la révision avant de publier une photo principale privée avec source/crédit. Ne change jamais les visuels scannés d’un album. Rôle de modification obligatoire. Un échec ne change pas la fiche.

Les réponses exactes MusicBrainz acceptent les variantes de casse ASCII du même UUID confirmé, pour le repli de pochette et la résolution Discogs. Une autre édition reste refusée même dans le même groupe de parution ; la confirmation enregistrée et les identifiants du fournisseur ne sont pas réécrits.

### POST /api/me/v1/physical-price

Corps `{id,currency}` ; EUR/USD/GBP/CHF/JPY/CAD/AUD. Un ID d’édition Discogs positif doit être confirmé sur la fiche, ou résolu depuis un unique lien exact d’édition conservé par MusicBrainz. Les liens de master, les liens contradictoires et les ressemblances de titre sont refusés ; cette consultation ne réécrit pas l’édition enregistrée. La réponse conserve `source,fetched_at,expires_at,kind:"lowest_asking_price",lowest_price:{value,currency}|null,num_for_sale,attribution`. Il s’agit du prix d’annonce le plus bas, pas d’une vente constatée ; l’observation temporaire expire en cinq heures au maximum et ne devient jamais automatiquement une estimation personnelle. Les valeurs fournisseur invalides sont refusées. Les routes fournisseurs renvoient 501 sans la fonctionnalité moteur `fetch`, et une erreur bornée quand le service ne répond pas.

Le format personnel 4 lit les versions 1 à 4. La sauvegarde complète 6 lit les versions 1 à 6 et inclut les originaux référencés ; la restauration contrôle les collisions avant toute publication d’une autre partie. Le budget photo global de sauvegarde est de 256 Mio binaires ; son dépassement refuse explicitement l’archive. Les copies, contenus, prêts et visuels originaux restent indépendants des scans musicaux.

## Sauvegardes personnelles

La capacité `account_backup_v1` ajoute `GET /api/me/v1/backup?kind=account` et `POST /api/me/v1/backup`. Chaque compte peut exporter ses propres données, avec un accès en lecture seule pour les auditeurs. La requête d’export se fait sans corps. Aucun paramètre ne permet de choisir un autre propriétaire. L’archive contient uniquement les données personnelles et photos originales gérées. Les accès, règles parentales, sources communes et données des autres comptes sont exclus. Les transferts sont indépendants du catalogue et des conclusions et conservent les contrôles habituels de session et d’admission parentale.

Le fichier `aede-account.json`, au format `aede-account-backup` version 1, contient favoris, annotations, notes, étoiles, historiques, listes de lecture, collections, éditions préférées, exclusions, préférences et objets physiques du compte, avec leurs photos originales. Les choix communs de classement et les identités de fichiers restent propres à l’installation. Un magasin illisible ou une photo originale manquante empêche un export incomplet. Le document est limité à 64 Mio et les originaux ont une borne inférieure avant encodage.

Les décisions de rattachement conservent leurs instantanés d’annulation. Le changement de propriétaire portable s’applique aussi à ces instantanés : une décision importée reste réversible pour le compte destinataire tant que ses données sont inchangées. Un enregistrement d’annulation illisible refuse l’archive au lieu de disparaître silencieusement, y compris dans les anciens exports dont les propriétaires imbriqués sont incohérents. Réexporter les données conservées à la source produit une archive cohérente. L’import refuse aussi les décisions de mise de côté et les annotations de relation qui seraient écartées lors de la restauration.

Lorsqu’un autre compte détient déjà l’identifiant d’une collection ou d’une playlist, l’élément restauré reçoit un nouvel identifiant stable. Les instantanés d’annulation utilisent le même identifiant pour les playlists concernées. Restaurer la même archive avec les mêmes données conservées réutilise ces identifiants.

Le POST reçoit `{kind:"account",document,apply:false}` pour préparer un aperçu sans écriture. L’application explicite du même document utilise `apply:true`, `revision` et `document_revision` renvoyées par cet aperçu. Une modification des données du compte, un changement de destination ou une nouvelle attribution d’identifiants renvoie `409 account_backup_changed`. L’activité d’un autre compte influe sur cette révision uniquement si elle change les identifiants attribués aux collections, playlists ou décisions de rattachement importées. Une archive globale, un propriétaire portable étranger ou `preserve_local_admin:true` est refusé. La capacité de traitement est réservée avant la lecture du corps, bornée à trente secondes.

Aède décode l’archive avant de verrouiller les données. L’aperçu utilise un verrou de lecture partagé et l’application confirmée prend le verrou d’écriture.

Le POST d’import n’accepte aucun paramètre d’URL. Son enveloppe doit être un objet et l’archive refuse les clés JSON répétées, y compris dans les objets imbriqués. Les paramètres non pris en charge sont refusés avant réception ou analyse du corps, et un tableau positionnel ne remplace pas les champs nommés.

La restauration remplace seulement les données du compte connecté. Les autres comptes, leurs accès et les compteurs parentaux sont conservés. Aède vérifie les limites et les collisions, puis prépare le fichier personnel de remplacement avant de publier les photos. Les originaux immuables sont publiés avant les métadonnées qui les référencent. Une interruption peut laisser des originaux non référencés et permet une reprise, sans écraser de photo existante. Il faut arrêter la lecture avant l’application. Les sessions restent actives. Le fichier personnel n’est pas chiffré : son emplacement de sauvegarde doit rester privé. Phémios propose séparément l’export des préférences, podcasts et articles de ce même compte.

Une session de compte, même administrateur, ne peut pas accéder aux archives de toute l’installation. Cette maintenance reste réservée à l’opérateur technique qui possède les fichiers du moteur.
