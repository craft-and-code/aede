# Bibliothèque native et travaux sur les médias

Pour l’application graphique serveur, le choix des dossiers, la connexion HTTPS, le statut et les journaux, consultez le [guide de l’App Aède](../desktop.md). Cette page décrit l’API des clients natifs comme Phémios.

Ces routes utilisent l’authentification par session Aède et les limites des travailleurs existants. Les lectures ne récupèrent jamais de données externes automatiquement.

La capacité `catalogue_reference_batches_v1` annonce le sélecteur `refs` pour les pages d’artistes et d’albums. Sa valeur est un tableau JSON encodé dans l’URL, de 200 références canoniques au plus et du type de la route. Il se combine uniquement avec `offset` et `limit`. La réponse suit l’ordre demandé, omet les références absentes et déduplique les résultats.

- `GET /api/v1/presentation/artists` et `GET /api/v1/presentation/albums` : pages du catalogue, références stables, participations, compilations, origines attribuées, biographies avec leurs crédits et disponibilité des images locales. Pagination `offset` et `limit` de 1 à 200. Les annotations personnelles sont exclues.

- `GET /api/v1/artwork` : paramètres `ref`, `kind` (`cover`, `portrait`, `banner`, `background`, `spectrum`) et éventuellement `size` de 1 à 2048. Les chemins sont résolus sur le serveur ; aucun chemin libre ni URL externe n’est accepté. Les vérifications de fichiers ouverts et les miniatures reprennent le lecteur d’images Subsonic, sans modifier les originaux. Les images natives et Subsonic partagent quatre places de transfert distinctes des quatre places audio. Un transfert natif conserve son permis pendant le rendu puis jusqu’à la libération du corps de réponse, même après l’annulation de la requête si le travailleur tourne encore.
- `GET /api/me/v1/annotations` : annotations paginées du compte connecté, uniquement pour les références présentes. L’édition reste sur la route singulière existante.
- `POST /api/me/v1/m3u` : objet `release` et `name`, création d’une liste privée et d’un M3U dans le dossier de données du serveur. `GET /api/me/v1/m3u` liste les résumés privés ; `GET /api/me/v1/m3u/{id}` prépare le téléchargement complet. Les répétitions sont conservées, les références manquantes et les chemins avec saut de ligne provoquent une erreur. Les chemins du M3U sont ceux du serveur ; la portabilité vers un lecteur relève du moteur de copie.
- `POST /api/admin/v1/analyze` et `POST /api/admin/v1/spectrum` : objet `release`, `force` facultatif et `threads` facultatif de 0 à 64. Réservées aux sessions administrateur en HTTPS ou HTTP local. La référence est résolue vers un album catalogué ; aucun argument exécutable libre n’est accepté. Le suivi et l’annulation utilisent les routes de tâches existantes. Une réponse 202 signifie accepté, pas terminé.

Les analyses et spectres créent des fichiers dérivés à côté de la musique du serveur ; ils ne modifient ni audio ni tags. Les essais doivent porter sur des copies isolées. La lecture physique, les sorties audio et la copie vers les lecteurs restent des étapes distinctes de validation du client.

Les albums exposent aussi `audio_formats` : les tuples source `(container, codec, sample_rate, bit_depth)` des fichiers de l’édition, dédupliqués et triés de façon déterministe. La fréquence est en Hz et la profondeur en bits ; les valeurs inconnues restent nulles. Les couples fréquence/profondeur restent associés, sans remplacer les formats mixtes par deux maxima indépendants. Une édition vide fournit un tableau vide. Cette projection publique lit uniquement le catalogue, sans ouvrir l’audio ni modifier les fichiers. Les clients peuvent accepter l’absence du champ pour les anciens moteurs et caches.

## Téléchargement des rapports FlacCompagnon

`GET /api/v1/analysis/report?ref=TOKEN` sélectionne une piste ou un album du catalogue actuel. `HEAD` valide la même sélection sans corps. Le JSON reprend l’enveloppe FlacCompagnon d’origine : `format`, `version`, `report.root`, `report.files`, `report.has_flac`, avec un nom de pièce jointe. Une piste fournit uniquement l’entrée de son fichier ; un album réunit les fichiers distincts dans l’ordre des pistes du catalogue, que les rapports initiaux couvrent un titre, un album ou un artiste. Tous les champs conservés de l’entrée source, y compris les champs inconnus et les anciens chemins après déplacement, restent présents. La racine décrit le dossier sélectionné du catalogue. Aucun sidecar n’est rouvert, aucun scan, enrichissement, analyse ou écriture ne démarre.

Chaque entrée exportée contient aussi la date exacte de la mesure conservée, sous la forme d’une chaîne décimale `aede_result_at_ns`, dont `"0"` pour une date inconnue. Cette métadonnée reprend la date des conclusions, même si une ancienne entrée source ne la contient pas, pour éviter qu’une réimportation donne à un ancien résultat la date de modification du téléchargement. Les mesures originales et les données source enregistrées restent inchangées ; ce champ est ajouté ou normalisé uniquement dans la réponse et compte dans sa limite finale de taille.

L’authentification de lecture et l’admission bornée existantes s’appliquent ; le compte est revérifié avant réponse. JSON `no-store` et `nosniff`. Seul `ref` est accepté, pour piste ou album, jamais un chemin. Limites : 2048 pistes et 16 Mio. Entité/analyse absente : 404 ; résultat périmé, ancienne donnée sans entrée source complète ou schéma non pris en charge : 409 ; sélection trop volumineuse : 413. Un album auquel il manque des analyses est refusé comme incomplet. Importer un rapport complet plus récent ou lancer explicitement une analyse permet de compléter les données. Les entrées d’erreur conservées restent celles de la source ; aucune mesure n’est inventée. La validité emploie la règle existante taille/date du catalogue, sans vérification supplémentaire du fichier sur disque.

Un administrateur peut envoyer un rapport JSON FlacCompagnon existant dans le champ texte `report` sur `POST /api/admin/v1/analysis/import`. Le rapport est limité à 16 Mio et doit contenir au moins un chemin de fichier. Aède réutilise les règles d’association de la CLI et conserve les conclusions sans modifier les fichiers audio ni leurs étiquettes. Un sélecteur exact `track` sur `POST /api/admin/v1/analyze` analyse le fichier de cette piste sans remplacer les rapports d’album.

## Couverture des crédits

`GET /api/v1/credit-audit` compte séparément les enregistrements canoniques et les éditions locales. Le filtre facultatif `status` sélectionne les éditions selon leur propre état ou celui de l’un de leurs enregistrements. Les totaux restent limités au catalogue visible et indépendants du filtre et de la pagination. Cette consultation utilise les données déjà enregistrées.

## Collections dynamiques depuis les filtres

Une collection peut conserver une expression `browse-v1:` suivie d’un objet JSON versionné : `view` (`artists`, `albums`, `compilations`, `countries`, `genres`), `mode` (`none`, `years`, `alphabet`, `both`), bornes inclusives `years` et `alphabet`, `includeUnknownYear`, `query`, et éventuellement `countries` (union des origines attribuées, null pour les origines inconnues) et `genre`. Les initiales vont de #=0 à Z=26. Une réglette masquée ne filtre pas. Les vues artistes appliquent les initiales aux artistes principaux ; les vues albums les appliquent aux titres. Les albums retenus contribuent toutes leurs pistes.

Ces critères restent dans le stockage existant des règles de collection. Leur résultat évolue avec le catalogue, les sources fiables et les annotations du compte courant. La recherche conserve ponctuation et articles, ignore la casse et les accents/ligatures occidentaux usuels, et porte sur les métadonnées projetées, les noms et valeurs des tags locaux et les annotations personnelles. Aucune récupération réseau n’est déclenchée. Champs inconnus, types, bornes ou taille invalides sont refusés. Les collections ordinaires gardent leur grammaire. La route publique `/api/v1/query` refuse ces critères qui peuvent lire des annotations privées.

`GET /api/me/v1/collection/albums?name=…` évalue la règle avec le compte authentifié et renvoie les références des albums actuels. L’option `create_only: true` à l’enregistrement refuse de remplacer une collection de même nom.

`DELETE /api/me/v1/history` exige le corps `{ "confirm": true }` : écoutes, scrobbles et compteurs du seul compte courant sont effacés ensemble. Annotations, collections, curseurs de lecture et autres comptes sont préservés. Une lecture active peut ensuite publier une nouvelle écoute. Un auditeur ne peut pas effectuer cette action.

`GET /api/v1/presentation/playback?ref=…` renvoie la discographie principale dans l’ordre chronologique partagé avec le CLI, ou les pistes d’un album, avec numéro et nombre total de pistes par album (limite de 4096 pistes). Les années inconnues viennent en dernier ; les pistes gardent leur ordre. Cette consultation ne lance pas de lecture.

La capacité additive `m3u_playback_selection` active les lectures authentifiées `GET /api/me/v1/m3u-files/{id}/playback` et `GET /api/me/v1/m3u/{id}/playback`. Elles renvoient la même projection ordonnée `items` et `scanned_at`, sans lancer de lecture ni écrire l’historique. Les fichiers surveillés conservent les contrôles de racines, exclusions, identité et isolation des exports privés. Les chemins relatifs sont résolus depuis le dossier de la liste, uniquement par correspondance avec les fichiers du catalogue actuel : aucune entrée ne déclenche de lecture de fichier ou de requête réseau. Une entrée inconnue, ambiguë ou désignant un flux refuse la sélection entière. Les exports privés utilisent uniquement les références du compte authentifié. L’ordre et les répétitions sont conservés, dans la limite de 4096 occurrences. Les deux sources refusent un fichier associé à plusieurs pistes du catalogue ; un index de chemins par requête évite de reparcourir le catalogue pour chaque occurrence privée. Un ancien serveur doit être mis à jour puis redémarré.


## Pistes d’album légères et capacités

`GET /api/v1/status`, authentifié, conserve la version d’API 1 et annonce `capabilities`, dont `dynamic_browse_collections` et `album_track_pages`. Un processus ancien peut ne pas les annoncer même si son exécutable a été reconstruit : redémarrer Aède charge le nouveau code. Le client peut alors refuser clairement une création depuis les filtres avant d’envoyer une règle non prise en charge.

`GET /api/v1/presentation/tracks?ref=RELEASE&offset=0&limit=50` renvoie `{items,total,offset,limit,scanned_at}`, avec 1 à 200 pistes par page dans l’ordre complet de l’édition. Chaque ligne contient `reference,title,disc_no,track_no,album_position,duration_ms,analysis_available,spectrum_available`. La position globale commence à 1 ; les numéros de disque/piste absents restent nuls. Les titres identiques sur des CD différents conservent des références distinctes. Cette lecture ne transporte aucun corps d’analyse, n’ouvre pas l’audio et ne réalise aucune mutation. L’ouverture explicite d’un résultat lit le détail `/api/v1/track` existant ; les exports JSON gardent leur contrat. Les références invalides ou ne désignant pas un album et les paramètres de pagination non pris en charge sont refusés.

## Catalogue complet des pistes et dates d’entrée

Sans `ref`, `GET /api/v1/presentation/tracks` parcourt toutes les positions du catalogue, y compris les titres sans album. `q` facultatif (1024 octets maximum) cherche dans les titres, noms d’albums/artistes, crédits et noms/valeurs des tags normalisés. Les pages gardent la limite de 1 à 200 lignes. La recherche parcourt les crédits une fois par requête, plutôt que de reparcourir toute leur table pour chaque piste. Chaque ligne ajoute `release` et `album_title`, nuls sans album ; `album_position` est également nul dans ce cas. `/api/v1/track` expose aussi numéros de disque/piste, propriétés audio, tags bruts et crédits avec leur source. La sélection de lecture accepte une référence de piste : une seule entrée, avec sa position et le nombre de pistes de son album réel ; sans album, référence nulle et 1/1.

Le [catalogue SQLite](../../coding/sqlite-track-prototype.md) ajoute `tracks_on_demand: true` et une chaîne décimale `tracks_revision` aux pages globales de pistes. Le client peut différer la copie de toutes les pistes et vérifier que ses pages successives proviennent de la même version. La taille des pages, l’ordre et les règles de recherche restent identiques.

Les pages indexées des artistes, albums, pistes globales et labels fournissent aussi une chaîne décimale facultative `catalog_revision`. Elle doit correspondre entre les pages réunies dans le même instantané. Les serveurs anciens et les comptes supervisés continuent à utiliser la date du scan.

La première page d’artistes sans filtre inclut aussi `catalogue_on_demand` pour les catalogues SQLite accessibles sans projection supervisée. Le résumé contient les nombres d’artistes, d’albums, de labels et de pistes, la `revision` de publication et l’intervalle des années connues, ou une valeur nulle. Le client peut utiliser `limit=1` pour cette vérification. Les pages d’albums et d’artistes acceptent une référence exacte `ref`, le tri par nom, l’ordre et les intervalles d’années ou d’initiales. Les pages d’albums peuvent aussi être limitées à un artiste, un label, une compilation ou un coffret. La fiche d’un label peut demander `metadata_only=true` et charger ses albums séparément.

Les pages SQLite d’albums acceptent la paire inclusive `added_min` et `added_max` (secondes Unix). La première date d’ajout des fichiers source de l’édition doit appartenir à cet intervalle, et chaque piste doit avoir une date connue.

La recherche par nom dans SQLite consulte aussi les alias conservés dans le catalogue. Elle peut retrouver un artiste par son identifiant MusicBrainz et un album par un alias de son artiste principal ou par son année d’édition.

`GET /api/v1/presentation/facets?kind=countries|genres` renvoie les choix paginés pour les artistes principaux d’albums du catalogue SQLite. Chaque pays fournit `{key,count}`. La clé est le code pays vérifié ou, à défaut, le nom de la zone. Une clé nulle regroupe les origines inconnues. Chaque genre fournit `{key}`. La réponse porte la même `catalog_revision` que les pages d’artistes et d’albums. La route des artistes accepte `view=countries&countries=[...]` ou `view=genres&genres=[...]`, avec des tableaux JSON encodés dans l’URL. Un artiste sans portrait peut fournir une référence `cover_release` pour illustrer sa fiche avec une pochette d’album. La route des albums accepte `view=composers&composers=[...]` avec les références exactes `artist:` et inclut le nom des compositeurs sur chaque ligne. Un tableau vide sélectionne toutes les lignes admissibles de la vue.


### Comparer des éditions

`GET /api/v1/presentation/edition-comparison?ref=RELEASE&edition=RELEASE` compare deux éditions locales distinctes d’un même groupe, visibles par le compte connecté. La réponse contient deux résumés `editions` dans l’ordre demandé et des lignes `rows` à deux cellules. Une piste est alignée lorsque son enregistrement identifié apparaît une seule fois dans chaque édition. Les pistes propres à la seconde édition gardent leur ordre et s’insèrent avant le prochain rapprochement lorsque leur position d’origine le permet. Les numéros et les durées d’origine restent visibles.

Les résumés donnent les formats source, le nombre de pistes avec une analyse à jour et les mesures de loudness et de True Peak disponibles pour l’album complet. Aède réutilise uniquement une mesure FlacCompagnon encore valide pour ce programme. Cette lecture ne lance aucune nouvelle analyse et la préférence du compte reste gérée par `/api/me/v1/preferred-edition`.

Le statut annonce aussi `track_catalog_pages` et `catalog_added_dates`. Les albums ajoutent `added_at` nullable : première observation la plus ancienne des fichiers dans le catalogue, en secondes Unix. Les scans préservent les dates connues par chemin. Les fichiers déjà présents dans les anciens catalogues restent sans date, même après relecture forcée ; un album qui en contient reste inconnu. Les nouveaux chemins sont datés au premier scan réussi. Un chemin supprimé puis ajouté à nouveau constitue une nouvelle observation. Ce champ persistant facultatif est distinct de la date de modification et de l’année de sortie. Ni audio ni tags ne sont écrits.

## Publication M3U dans la bibliothèque

`POST /api/me/v1/m3u` accepte aussi `library:true`, réservé au compte administrateur avec le profil administratif, en HTTPS ou HTTP local. Aède reprend le plan de la commande `playlist` : fichier nommé d’après le dossier, chemins relatifs, album complet et discographie chronologique dans le dossier artiste lorsqu’il est identifiable et distinct d’une racine surveillée. `library_files` confirme les destinations ; `library_m3u_publication` annonce cette capacité. Les fichiers audio et leurs tags restent intacts. Les destinations doivent appartenir aux racines disponibles du catalogue. Une erreur sur plusieurs fichiers est signalée, mais les fichiers déjà publiés et la liste privée peuvent subsister. Une sélection privée identique réutilise son identifiant et recrée son export supprimé.

## Couverture des analyses conservées

`GET /api/v1/presentation/analysis` accepte `offset`, `limit` (200 maximum) et une recherche `q` sur le titre de l’album ou son artiste principal. La capacité `analysis_coverage` annonce cette lecture. Chaque album expose sa référence, son titre, son artiste, ses pistes et les nombres disjoints `current`, `stale`, `failed`, `missing`, ainsi que `spectra` pour les images disponibles. Seuls les résultats FlacCompagnon comptent ; une erreur actuelle est un échec, et une ancienne taille/date de modification signifie un résultat périmé. La couverture suit le dernier scan, sans refaire de contrôle. Le résumé porte sur tous les fichiers du catalogue, y compris sans album ; les spectres sont vérifiés uniquement dans la fenêtre affichée. Cette lecture ne lance aucun traitement et n’écrit aucun fichier.

## Lecture de label et sélections dynamiques

La sélection de lecture accepte aussi une référence de label : seules ses éditions associées sont sélectionnées, dans l’ordre chronologique commun des albums, puis l’ordre original des pistes. Les positions/nombres par album et la limite de 4096 pistes restent inchangés. `label_playback` annonce cette extension.

Une règle `browse-v1:` avec `view: "label"` exige une référence stable originale `label` de type Label. Les filtres d’années, d’initiales des titres et de recherche s’appliquent aux éditions de ce label. Les autres vues refusent ce champ ; une référence absente ou d’un autre type est refusée ; un label valide retiré donne une sélection vide. Les futures éditions correspondantes rejoignent la collection à son évaluation, sans enregistrer d’identifiant numérique de catalogue. `dynamic_browse_label` annonce cette extension. Le client conserve séparément la bibliothèque et le compte d’origine, sans enregistrer son espace de noms dans la règle.

Si l’administration fetch est disponible avec le réseau activé, `fetch_discogs` annonce le champ explicite `discogs` des tâches. Le GET d’un label reste local et ne lance jamais d’enrichissement.


Les pages de labels acceptent également `sort=albums` et `order=asc|desc` pour trier tous les labels filtrés par nombre d’albums avant pagination. Les égalités utilisent le nom et la clé de manière déterministe. Ce tri est refusé pour les autres listes du catalogue. La capacité `label_album_sort` l’annonce. La lecture d’un label et sa discographie chronologique partagent la règle d’ordre des albums du serveur.

### Intégrité conservée

Chaque ligne de couverture expose `integrity:{ok,ko,no_hash,unchecked,unsupported,stale,md5,crc}`. Les six premiers compteurs répartissent toutes les pistes de l’album. Pour FLAC, seuls les résultats FlacCompagnon applicables donnent un MD5 OK, KO ou une signature absente. Un résultat manquant, non vérifié ou une erreur ne prouve pas l’intégrité ; un rapport ancien reste périmé. Ogg utilise séparément le CRC des pages enregistré par Aède, pas un MD5 audio. Les autres formats affichent une absence de contrôle disponible, jamais un succès inventé. La consultation ne décode pas l’audio et ne lance aucun contrôle.

## Albums par compositeurs

La présentation des albums ajoute `composers`, une liste dédupliquée de lignes `{reference}` contenant les identités stables d’artistes possédant un crédit local exact `composer` sur l’édition, une de ses pistes, un enregistrement ou une œuvre associée. L’artiste principal, un interprète ou un parolier n’est jamais considéré automatiquement comme compositeur. L’index du graphe est calculé une seule fois par page ou évaluation, sans ouvrir l’audio ni interroger de service externe. Les affirmations externes non acceptées ne sont pas incluses. Une liste vide confirme l’absence de crédit ; les anciens serveurs omettent ce champ.

La capacité `dynamic_browse_composers` annonce la vue `composers` de `browse-v1`, avec un tableau requis `composers` contenant au maximum 100 références originales d’artistes. Une sélection vide inclut toutes les éditions ayant un compositeur ; plusieurs références forment une union croisée avec les autres filtres. Chaque édition retenue contribue toutes ses pistes. Une identité supprimée ne correspond plus à rien. Les autres vues refusent ce champ. Aucun changement de format du catalogue ou de version d’API : mettre à jour et redémarrer le moteur, puis synchroniser explicitement le catalogue du client pour conserver ces associations hors connexion.

## Export des originaux vers un lecteur externe

La capacité authentifiée `original_exports` fournit un plan borné de pistes sélectionnées et un flux des fichiers originaux, indépendamment de la lecture et sans événement d’historique. Voir [la copie](../copying.md#export-des-originaux-vers-une-application-desktop) pour les limites, jetons de version et autorisations. Phémios prépare temporairement un original puis réutilise les règles de copie et conversion d’Aède.

Les routes sont `POST /api/me/v1/exports/plan` et `GET /api/me/v1/exports/original` ; cette dernière exige les paramètres `ref` et `stamp`. Les plans renvoient les clés conservatrices `key` de chaque composant du chemin, issues de la politique de nommage de la copie, pour refuser les collisions entre lots.

## Identité stable des collections

Les vues de collection incluent un `id` opaque indépendant du nom et de la règle. La capacité `collection_identity` permet un sélecteur unique `id` ou `name` pour GET/PATCH/DELETE `/api/me/v1/collection` et GET `/api/me/v1/collection/albums`, ainsi que leurs équivalents administratifs. PUT conserve le sélecteur par nom. Le renommage atomique conserve ID, règle et date de création ; les collisions sont refusées. Un ID ne donne aucun droit sur un autre propriétaire. Supprimer puis recréer un nom produit un nouvel ID.

Le format personnel 3 conserve les identifiants dans les sauvegardes et fusions. Les formats 1/2 restent lisibles sans réécriture : un ID manquant reçoit une identité de migration déterministe `collection-legacy-…` calculée à partir du propriétaire, du nom initial et de la date de création, avec encodage non ambigu. La prochaine écriture réussie sous verrou la persiste. Les nouvelles collections reçoivent un ID aléatoire du système ; une défaillance est propagée avant mutation. Les ID invalides, dupliqués et les doublons propriétaire/nom normalisé sont refusés en préservant le fichier. Une fusion retrouve d'abord l'ID et conserve les données locales si un renommage entre en collision ; un rapprochement par nom conserve l'identité locale. Sauvegardez `user.json` avant la mise à niveau : les anciens moteurs refusent le format 3. Ne retirez pas les ID et ne changez pas le numéro de format pour rétrograder ; utilisez une sauvegarde antérieure dans une installation isolée.

## Logos des labels

La capacité additive `label_logos` expose la présence `logo` sur les lignes de `/api/v1/labels` et les détails de `/api/v1/label`. `/api/v1/artwork?ref=<référence-label>&kind=logo` sert uniquement le JPEG/PNG statique déjà enregistré dans le dossier protégé `assets/labels/<identifiant MusicBrainz>/`, comme l’enrichissement Fanart.tv explicite. Les identifiants locaux exacts et les identités MusicBrainz identifiées/acceptées sont admissibles ; les suggestions par nom, les sources rejetées et les identifiants prenant la forme d’un chemin ne le sont pas. Les limites d’images, les contrôles de fichiers, la projection parentale et la validation finale du compte restent applicables. Une lecture GET ne contacte jamais Fanart.tv et n’écrit aucune image source. La présence reste indicative : le client conserve une icône de remplacement si le fichier devient indisponible. Les anciens serveurs omettent ce champ et cette capacité.

## Portraits des contributeurs

Un import explicite sans nom de fichier suit l’image déclarée sur la fiche Wikidata de l’artiste MusicBrainz. Il renvoie `null` quand aucune image compatible n’est liée. Le téléchargement sur sélection manuelle reste disponible. La passe `portraits` traite aussi les contributeurs et membres identifiés par des crédits et relations fiables. La progression indique les étapes terminées et les portraits de contributeurs traités.

Le champ `portrait` de la réponse à `GET /api/v1/music` indique l’identifiant MusicBrainz du contributeur ou du membre, l’attribution éventuelle et la disponibilité de l’import. Un administrateur peut soumettre le nom d’un fichier JPEG ou PNG de Commons à `POST /api/admin/v1/contributor-portrait` avec `{"reference":"artist:mbid:…","filename":"Portrait.jpg"}`. La personne doit être connue du catalogue, de ses crédits ou de ses relations d’appartenance à un groupe.

Aède conserve l’image, sa source, son auteur et sa licence ensemble dans `assets/artists/<mbid>/commons-portrait`, sous son répertoire de données. Si Commons indique le domaine public sans fournir d’URL de licence générique, l’attribution renvoie aux conditions de réutilisation du fichier exact. Le premier import est conservé. Le client lit le portrait par `GET /api/v1/artwork?ref=…&kind=contributor-portrait`, avec les contrôles habituels de visibilité du catalogue. L’ouverture d’une fiche ne contacte jamais Commons.

## Provenance et noms d’affichage des artistes

`GET /api/v1/provenance?ref=…` expose les dernières réponses conservées, avec leur date, leur confiance, les validations et les écarts disponibles. Le serveur affiche au plus 32 réponses et signale les faits abrégés. La fiche Piste peut aussi fournir l’empreinte Chromaprint du fichier et la réponse AcoustID, séparément, avec une indication si cette réponse précède la version actuelle du fichier.

Lorsque le contrôle parental filtre des artistes, la provenance conserve la source, la date et les informations de validation et signale `details_withheld`. Les faits bruts, identifiants et écarts peuvent citer des artistes bloqués hors du catalogue visible. Aède masque ces valeurs. La fiche Piste conserve l’empreinte locale et masque la réponse externe AcoustID selon la même règle.

Un administrateur modifie le nom de tri et les alias avec `PUT /api/admin/v1/artist-display`. La requête contient la référence exacte et les valeurs `expected` et `value`, chacune avec `sort_name` et `aliases`. Les corrections restent dans le répertoire de données d’Aède et alimentent la présentation et la recherche littérale des artistes.

## Pistes des ISO SACD

La capacité `sacd_catalogue_tracks` annonce les pistes séparées de la zone préférée d’un ISO, conservé comme un seul fichier physique en lecture seule. Chaque référence sélectionne une piste de sa table, avec son titre, son numéro, sa durée, sa forme d’onde et son identité pour les files PCM/DoP et l’historique. Un scan ordinaire remplace les anciennes entrées de programme complet. Les anciennes références personnelles restent historiques sans être attribuées à la première piste. Voir la [migration du catalogue](../../design/sacd-catalogue.md).

Les analyses, spectrogrammes, paroles et descripteurs acoustiques du programme complet ne deviennent pas des résultats par piste. La capacité `sacd_track_exports` annonce les téléchargements et copies de chaque piste en DFF conservant les bits DSD, avec taille exacte, noms distincts, requêtes partielles et contrôles habituels d’accès/révocation. DST est décompressé sans conversion PCM. Les playlists de destination désignent les DFF exportés. Le M3U direct de la bibliothèque, Subsonic et les lecteurs réseau refusent encore ces sélections. Une reconstruction ou mise à jour des applications clientes reste distincte.

La capacité `sacd_pcm_export_plans` autorise les recettes FLAC/WAV des pistes SACD. Les plans conservent le DFF original contrôlé comme fichier intermédiaire et annoncent les noms PCM de destination ; le moteur de conversion Aède actualisé réalise la conversion native filtrée en PCM24/88,2 kHz côté transfert client. Le téléchargement original reste en DFF.

Pour tenir compte des pistes masquées par le compte courant, utilisez `GET /api/me/v1/presentation/playback?ref=...` lorsque la capacité `album_track_visibility` est annoncée. Le paramètre facultatif `track=...` conserve la lecture explicite d’une ligne dans le contexte de son album. La présentation publique reste indépendante des préférences privées. Voir le [masquage des pistes](personal.md#track-visibility-during-album-playback).

Le même objet édition peut inclure `credit_coverage` : le nombre d’enregistrements distincts dans chaque état, l’état de recherche de cette édition précise et le nombre de crédits d’édition ajoutés manuellement. Le calcul réutilise celui de `aede credits` et ne déclenche aucun enrichissement.

## Découvrir depuis un titre

Avec la capacité `track_discovery`, un compte nommé peut appeler `GET /api/me/v1/presentation/track-discovery?ref=TRACK`. Aède renvoie la référence demandée et au maximum 24 pistes avec la raison de chaque proposition. Les rapprochements s’appuient sur une œuvre identifiée en commun, un même contributeur avec le même rôle ou instrument, ou deux tempos à jour espacés d’au plus six BPM. La simple mention d’un artiste et les qualificatifs d’instruments sont exclus comme motifs de rapprochement. Chaque type de raison fournit au plus huit pistes. La recherche de tempos réutilise les mesures en cache, dans la limite de 16 384 fichiers du catalogue acoustique.

Aède écarte l’enregistrement de départ, les autres placements d’un enregistrement déjà proposé et les titres masqués par le compte. Le contrôle parental limite le catalogue consulté et masque les affirmations de sources qui pourraient citer des artistes hors de ce catalogue. La requête ne lance aucune analyse et l’ajout des pistes cochées passe par l’opération de file de lecture existante.
