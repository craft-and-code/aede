# Scanner, enrichir, suivre et annuler les tâches

Chaque requête utilise [l’authentification d’administration](administration.md). Les exemples supposent que `AEDE_ADMIN_TOKEN` contient le secret du serveur actif. Les chemins du corps désignent **l’ordinateur serveur**. Les routes de tâches refusent les paramètres d’URL.

## POST /api/admin/v1/scan — sans corps

Le mode de compatibilité rescane les racines suivies de manière synchrone, en conservant exclusions, fusions d’artistes et conclusions indépendantes. La connexion attend la sauvegarde et la publication.

Si le client se déconnecte après l’acceptation du scan, le serveur publie quand même le catalogue sauvegardé et émet l’événement final.

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/scan' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 200 avec `{status:"completed",scanned_at,files}`. La date est en secondes Unix et files compte les fichiers du catalogue découvert. Ce mode n’ajoute pas de dossiers par un corps et n’est pas une tâche HTTP asynchrone consultable. Un autre rédacteur donne `409 store_busy` ; échec de scan/stockage : `500 scan_failed` ou `store_error`. Envoyez `{}` pour choisir le mode asynchrone.

## POST /api/admin/v1/scan — objet JSON

Un objet, même vide, crée une tâche de scan asynchrone :

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/scan' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"folders":["/chemin/vers/musique"],"full":false,"threads":0}'
```

| Champ | Type/défaut | Sens |
| --- | --- | --- |
| `folders` | tableau de textes, vide | Ajoute des racines absolues sur le serveur ; vide rescane celles déjà suivies. Maximum 64 chemins, 4096 octets chacun, sans NUL. |
| `replace` | booléen, false | Remplace les racines suivies au lieu d’ajouter ; exige un dossier au moins. Change explicitement la sélection, sans supprimer l’audio. |
| `full` | booléen, false | Relit les tags même si un scan incrémental pouvait réutiliser les données ; conserve exclusions/conclusions. |
| `threads` | entier, automatique si absent | 0 choisit automatiquement ; plage acceptée 0–64. |
| `follow_symlinks` | booléen, false | Suit les liens symboliques pendant la découverte. |
| `include_hidden` | booléen, false | Inclut les éléments cachés. |

Renvoie HTTP 202, par exemple `{"task_id":1,"status":"queued","status_url":"/api/admin/v1/tasks/1"}`. **202 signifie accepté, pas terminé**. Conservez ID/adresse et suivez la tâche. Chemin/combinaison invalide : `400 invalid_parameters` ; JSON/champ inconnu : `400 invalid_body` ; capacité : `503 task_limit`.

## POST /api/admin/v1/fingerprint

Envoyez `{}` avec un compte administrateur pour calculer les empreintes Chromaprint manquantes des fichiers catalogués via `aede fingerprint --missing`. Le serveur doit disposer de `fpcalc`. La tâche conserve les empreintes existantes et n’interroge pas AcoustID. La capacité `fingerprint_job` signale sa disponibilité.

La réponse HTTP 202 fournit un identifiant de tâche. Le suivi utilise `task_kind:"fingerprint"` et la phase `progress.phase:"fingerprint"` avec le nombre de fichiers traités, le total et le nombre d’échecs lorsqu’ils sont disponibles.


## Visuels de la bibliothèque

La lecture du diagnostic des visuels utilise les paramètres d’URL et exige un corps vide.

`GET /api/v1/artwork/missing` (capacité `missing_artist_artwork_v2`) vérifie la présence locale des logos, arrière-plans, bannières et photos des artistes principaux des albums, comme dans la vue Artistes. Le paramètre `kind` vaut `all`, `logo`, `background`, `banner` ou `portrait`. La réponse indique le nombre d’artistes principaux (`artist_count`), le nombre d’artistes auxquels il manque au moins un visuel (`missing_artists`) et les compteurs par type (`missing`). Chaque ligne indique la référence de l’artiste, son nom et tous ses types de visuels manquants. Le contrôle utilise les mêmes emplacements que l’affichage, sans requête externe.

### Logos des labels

`GET /api/v1/label-logos/missing` (capacité `missing_label_logos_v1`) renvoie la liste paginée des labels dépourvus de logo, avec `offset`, `limit`, `total`, `items`, `max_import_bytes` et `import_supported`. Chaque ligne contient `reference`, `name` et `searchable`. La lecture est locale. L’import d’un logo fait évoluer `artwork_revision` dans `GET /api/v1/library`, ce qui permet aux clients connectés d’actualiser les images indépendamment du catalogue de lecture.

Un administrateur peut envoyer `{"reference":"label:example"}` à `POST /api/admin/v1/label-logo`. Aède essaie Fanart.tv si une clé est configurée, puis suit la propriété P154 de l’identité Wikidata liée au label MusicBrainz. Les logos SVG de Commons sont récupérés sous forme de PNG fourni par Commons, avec leur provenance et leur licence. Une requête avec `bytes` (tableau d’octets) importe un PNG ou JPEG local de 1 Mio maximum, même sans identifiant MusicBrainz. La réponse donne la provenance, ou `null` si la recherche n’a rien trouvé. Les images existantes sont réutilisées et les dossiers audio restent intacts.

Les moteurs qui annoncent `label_logo_discogs_image_v1` acceptent `"discogs_image":true` avec `"discogs_fallback":true` pour demander un visuel du label Discogs exact. Aède privilégie une image principale dont l’URL est exploitable, puis examine les autres images proposées. Une liste d’images illisible renvoie `unavailable`. Un aperçu réussi fournit une image JPEG ou PNG validée et un `ttl_seconds` de 3600. Phémios garde cet aperçu en mémoire pendant la session et affiche l’attribution avec un lien vers Discogs.

La capacité `label_logo_discogs_token_v1` autorise aussi le champ `discogs_token` pour ce POST explicite de repli d’image d’un label. Le jeton doit comporter entre 10 et 128 lettres/chiffres ASCII, tirets, points ou traits de soulignement. Il ne peut accompagner ni des octets importés ni une référence d’artiste. Il remplace `AEDE_DISCOGS_TOKEN` uniquement pour la requête courante, sans être enregistré ni renvoyé. Sans ce champ, le repli vers l’environnement est conservé. Le client vérifie la capacité avant de transmettre le jeton ; les tâches générales d’enrichissement n’acceptent pas ce champ. Un refus d’accès à l’API Discogs (HTTP 401/403) renvoie `discogs_status: "authentication_required"`, distinct de `unavailable` et `missing`, sans corps de réponse du fournisseur ni identifiant secret.

### Prévisualisation et validation des visuels

La capacité `artwork_review_v1` ajoute `preview:true` et `kind` (`logo`, `portrait`, `banner`, `background`) à ce POST. Les photos, bannières et arrière-plans exigent une référence d’artiste ; les labels acceptent uniquement les logos. La recherche suit l’identité MusicBrainz exacte et les fournisseurs Commons/Fanart existants. Les logos de labels peuvent demander le repli Discogs explicite avec son jeton. Cette étape n’écrit ni visuel ni correspondance dans la bibliothèque.

Une image trouvée renvoie `{candidate,preview,origin}` : une vignette de 256 px, de 192 Kio maximum et valable 600 secondes, accompagnée d’un identifiant opaque. Le moteur conserve en mémoire les quatre aperçus les plus récents pour l’ensemble du processus, avec un original de 8 Mio au plus pour chacun. Les opérations suivantes purgent les entrées expirées ; l’arrêt du moteur libère tout.

La confirmation utilise `{reference,kind,candidate,accept:true}` ; le rejet utilise `accept:false`. Le moteur vérifie à nouveau l’administrateur, le compte, la référence, le type de visuel et l’identité actuelle. Un visuel d’artiste de la même famille ou un logo de label déjà présent renvoie HTTP 409 `artwork_exists`. Les visuels d’artistes sont copiés sous leur nom canonique dans le dossier déterminé par la bibliothèque, avec un document de provenance `*.source.json`. Les logos de labels utilisent leur emplacement attribué dans les assets. Une sélection Discogs confirmée garde sa page source ; l’ancien parcours Discogs reste temporaire. Le rejet libère l’original sans l’enregistrer. Un aperçu expiré ou évincé renvoie HTTP 410 `artwork_candidate_expired`. Après un refus d’enregistrement, l’aperçu garde son âge et sa date d’expiration d’origine, y compris pour le choix des quatre aperçus à conserver. Aucun secret ni URL arbitraire du client n’est conservé dans les images ou leur provenance.

## POST /api/admin/v1/fetch

Exige un objet JSON. Fetch est l’étape en ligne explicitement demandée : il obtient des informations attribuées sans remplacer les tags locaux.

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/fetch' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"targets":["Miles Davis"],"summaries":true,"lang":"fr","dry_run":true}'
```

Cet exemple prévisualise le travail sans contacter les services externes. Retirez `dry_run:true` lorsque vous souhaitez l’effectuer. Même réponse HTTP 202 de tâche en attente que pour scan ; le statut ultérieur aura `task_kind:"identification"`.

Tous les booléens valent false par défaut ; targets est vide. **`{}` n’est pas une absence d’action** : sans choix de passe, il lance l’identification MusicBrainz habituelle de la CLI.

| Champ(s) | Sens / contraintes |
| --- | --- |
| `musicbrainz` | Identifie les artistes et albums avant les passes secondaires dans la même tâche. Réutilise les réponses enregistrées sauf avec `full` et conserve le périmètre, la prévisualisation et l’annulation. Capacité `fetch_musicbrainz_first`. Une requête d’identification en échec après ses tentatives arrête la suite. Les réponses déjà enregistrées sont conservées. Une réponse en cache ou une absence de correspondance permet aux passes suivantes de démarrer. |
| `targets` | Au plus 64 noms d’artistes/albums ou chemins de dossiers serveur non vides, 4096 octets chacun, sans NUL. Un chemin absolu évite l’ambiguïté de dossier. |
| `summaries` | Télécharge les textes d’artistes/labels via les sources de la CLI. |
| `artist` | Référence locale exacte d’artiste, avec `summaries` seul, sans `targets` ni autre passe. Capacité `fetch_artist_summary_links` ; voir [la validation des correspondances](source-review.md). |
| `discography` | Télécharge la discographie pour examiner ensuite les albums manquants. |
| `covers` | Obtient les informations de pochettes ; leur téléchargement exige `images`. |
| `lyrics` | Recherche explicitement les paroles, jamais activées implicitement. |
| `identify` | Active la passe d’identification CLI. |
| `credits` | Obtient les crédits d’albums/interprétations/œuvres avec leur périmètre existant. |
| `recordings` | Obtient l’identification/information des enregistrements. |
| `portraits` | Obtient les portraits d’artistes pris en charge. |
| `logos` | Obtient les logos d’artistes/labels pris en charge. |
| `labels` | Obtient les informations de labels. |
| `discogs` | Récupère explicitement les biographies des labels depuis Discogs ; respecte la sélection, dry-run et les profils récents conservés. |
| `fanart` | Active les familles d’illustrations Fanart.tv. |
| `banners` | Inclut les bannières ; exige `logos` ou `fanart`. |
| `images` | Télécharge les pochettes ; exige `covers`. |
| `size` | Texte `250`, `500`, `1200`, `original` ; `full` est un alias d’original. Exige `covers`. |
| `lang` | Langues de textes selon la CLI ; texte non vide, au plus 256 octets/sans NUL. |
| `full` | Répète les recherches déjà enregistrées. |
| `dry_run` | Prévisualise sans requête externe. |
| `yes` | Accepte explicitement la confirmation d’un grand traitement ; HTTP n’attend pas de réponse interactive. |
| `no_logo,no_label_logo,no_portrait,no_background,no_banner,no_album_cover,no_cdart` | Exclusions booléennes de familles d’images ; toutes exigent `fanart`. Ne combinez pas `logos` avec `no_logo` ou `no_label_logo`, ni `banners` avec `no_banner`. |

Quand la passe de portraits des contributeurs publie `phase: "portraits"`, ses derniers compteurs restent consultables après la fin de l’enrichissement. L’état de la tâche indique le résultat du traitement complet.

Dépendances et choix suivent [le guide des sources](../../sources.md). Les clés des services viennent par défaut du serveur. Un administrateur authentifié peut fournir `service_keys: {fanarttv?: string, acoustid?: string, acoustid_user?: string}` pour cette tâche uniquement : valeurs non vides, 1024 octets maximum, sans caractères de contrôle. Les clés absentes conservent les valeurs du serveur, dont `AEDE_ACOUSTID_KEY` et `AEDE_ACOUSTID_USER_KEY`. La capacité `acoustid_user_key_v1` annonce la prise en charge de la clé personnelle. Aède ne les enregistre pas, ne les inclut pas dans les informations de tâche et ne permet de modifier ni autres variables d’environnement, ni dossier de données, ni arguments d’exécutable. La capacité `fetch_service_keys` est annoncée avec le profil administratif ; HTTPS exige une session administrateur nominative. Le processus CLI reçoit les clés uniquement dans son environnement et masque leurs valeurs dans les sorties capturées. Limites de débit, sauvegarde de progression et absence d’écrasement restent actives. Images/paroles peuvent créer des fichiers dérivés à côté de la musique ; audio/tags restent intacts. Sans `yes`, une tâche non interactive nécessitant confirmation échoue au lieu d’attendre. Options/plages invalides : 400 ; une tâche acceptée peut ensuite échouer dans son résultat.

## GET /api/admin/v1/tasks/{id}

Utilisez l’ID numérique du scan/fetch soumis en JSON, pas une référence du catalogue ni un ID CLI délégué.

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/tasks/1' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 200 avec :

```json
{"task_id":1,"task_kind":"scan","status":"completed","cancel_requested":false,"result":{"exit_code":0,"stdout":"...","stderr":"","output_truncated":false},"error":null}
```

Statuts : `queued,running,completed,failed,cancelled`. Result est null jusqu’à disponibilité ; stdout et stderr sont limités chacun à 64 Kio. `output_truncated:true` indique un affichage incomplet. Un échec contient `error:{code,message}`. Le code de sortie 0 indique que le worker a réussi. Le statut de la tâche tient aussi compte de la validation du rapport et de la publication du catalogue. Interrogez avec un délai raisonnable ; [activity](events.md) annonce les phases mais ne conserve pas durablement les résultats. ID inconnu/expiré : `404 task_not_found` ; il doit être un entier décimal strictement positif (sinon `400 invalid_task_id`). Un échec imprévu du registre donne `500 task_error`. Les tâches déléguées et le scan de compatibilité sans corps ne sont pas sélectionnables ici.

### HEAD /api/admin/v1/tasks/{id}

Même authentification/validation, statut/en-têtes sans résultat. `curl -I URL -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"` vérifie l’existence.

## POST /api/admin/v1/tasks/{id}/cancel

Sans corps ni paramètres d’URL.

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/tasks/1/cancel' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Renvoie HTTP 202 `{task_id,status:"cancel_requested",status_url}`. C’est une demande d’arrêt à un point sûr, pas la preuve d’un arrêt déjà effectué. Suivez jusqu’au statut final. La progression enregistrée **n’est pas annulée**. Tâche finie : `409 task_not_cancellable` ; ID inconnu/expiré : 404.

## Durée de vie et nouvelle tentative

Dès que le résultat entre en publication, une demande d’annulation renvoie `409 task_not_cancellable`. La tâche reste active jusqu’à l’émission de son événement final. La tâche reste en file d’attente tant qu’aucun worker ne la prend en charge. Si elle est annulée pendant cette attente, le worker ne lance aucun traitement et le serveur émet uniquement l’événement final d’annulation. Les compteurs de progression cessent d’évoluer dès le début de la publication ou la fin de la tâche.

Après la fin du traitement, le serveur réessaie brièvement la publication si une autre opération tient le verrou d’écriture. Si le traitement a réussi mais que le catalogue ne peut pas être publié, la tâche renvoie `catalog_reload_failed` et conserve le résultat original du worker. Une commande déléguée signale aussi cet échec de publication et renvoie le code 1 si son sous-processus s’était terminé avec succès.

Maximum quatre tâches HTTP actives et 64 dossiers conservés ; les plus anciennes tâches terminées sont évincées. Les tâches attendent le verrou partagé et survivent à la déconnexion du client. L’arrêt propre du serveur les attend : annulez d’abord un long fetch à interrompre. ID/résultats vivent seulement en mémoire et disparaissent au redémarrage.

Un POST dont la réponse a été perdue peut déjà avoir démarré. Les soumissions ne sont pas idempotentes : ne les répétez pas aveuglément. Reconnectez-vous/suivez un ID conservé et examinez activité/journaux avant une nouvelle soumission. La récupération ne rembobine ni requêtes externes ni résultats partiels sauvegardés.

## POST /api/admin/v1/lyrics

Un administrateur authentifié peut envoyer `{track:"track:..."}`. Le serveur valide le fichier actuel de cette piste et transmet uniquement celui-ci au worker d'enrichissement annulable existant avec `lyrics:true,yes:true`. La capacité `fetch_track_lyrics` annonce cette route. Aucun chemin arbitraire fourni par le client n'est accepté ; les références d'album ou d'artiste sont refusées. LRCLIB et le cache public facultatif de Better Lyrics sont utilisés sans clé API configurée ; un cache manquant ne remplace pas une réponse texte valide. Les erreurs du fournisseur et absences de correspondance restent dans le résultat de la tâche. Les paroles existantes, fichiers audio et tags sont conservés. `/api/v1/lyrics` découvre un nouveau LRC adjacent sans rescanner le catalogue. HTTPS exige une session administrateur nominative.

La capacité `lyrics_versions` ajoute le type de tâche `lyrics` et le champ
optionnel `candidate_id` (entier positif). La sortie bornée d’une tâche terminée
contient une ligne `AEDE_LYRICS_RESULT <json>` de statut `written`, `missing`,
`instrumental` ou `choose`. Ce dernier ne crée aucun fichier et fournit jusqu’à
20 versions avec `id`, `album`, `duration_secs` et éventuellement `first_cue_ms`.
Renvoyez la même piste avec l’identifiant choisi : le worker vérifie à nouveau la
correspondance. Le résultat de la tâche n’inclut aucune parole.

L’état de la tâche contient la `reference` canonique de la piste et la progression `enrichment` transmise par le worker lorsqu’elle est disponible.

## POST /api/admin/v1/generate

Un administrateur local peut soumettre `{"steps":["analyze","spectrum","m3u","lyrics"]}` pour traiter la bibliothèque par étapes successives. `library_generations` annonce ce contrat. Il faut une à quatre étapes distinctes ; les champs inconnus, chemins et arguments arbitraires sont refusés. Les dossiers surveillés viennent du catalogue du serveur. Les analyses FlacCompagnon et les spectrogrammes utilisent un seul worker ; les M3U sont générés dans les dossiers d’albums, sans dériver un dossier d’artiste hors des racines. Les paroles utilisent explicitement la passe existante, avec priorité aux réponses synchronisées de LRCLIB et au cache public de Better Lyrics. Les fichiers audio et leurs tags restent intacts.

Une seule génération réserve le registre administratif ; aucune autre tâche administrative ne peut démarrer en parallèle. Les résultats déjà présents sont réutilisés selon les règles des commandes. Une étape terminée avec des erreurs est signalée, les étapes suivantes restent exécutées et le résultat final demeure en échec. L’annulation arrête la suite et conserve ce qui a été terminé. La tâche appartient à Aède et continue quand le client ferme sa vue ou sa connexion. Les identifiants et journaux restent bornés et propres au processus serveur. Le suivi et l’annulation utilisent les routes de tâches existantes. Les types `library_generation_analyze`, `library_generation_spectrum`, `library_generation_m3u`, `library_generation_lyrics` ou `library_generation` identifient l’action ; l’étape paroles exige la fonctionnalité fetch. Cette exclusion couvre aussi les commandes CLI déléguées par Unix, dans les deux sens. La restauration et l’oubli sélectif sont refusés pendant une commande déléguée, y compris une analyse hors de ses courtes sections sous verrou d’écriture. La réservation reste active jusqu’au drainage des sorties et au rechargement du catalogue. Tâches HTTP et commandes Unix conservent leurs capacités, registres de résultats et routes d’annulation distincts ; les travaux HTTP ordinaires compatibles restent autorisés en parallèle d’une commande déléguée.

Sur Unix, les sous-processus appartiennent à un groupe séparé et l’annulation arrête ce groupe, y compris les encodeurs imbriqués, sans signaler le serveur ou son lecteur. Les tests hôtes vérifient la fermeture des pipes hérités, même lorsque le processus principal se termine avant ses descendants. La vérification native Windows reste distincte. La limitation à un worker réduit la concurrence ; elle ne certifie pas une lecture physique sans interruption sous toute charge système.


## POST /api/admin/v1/check

Test complet de décodage d’un album: `{"release":"release:…"}`. Un administrateur authentifié lance un décodage neuf, séquentiel, des fichiers catalogués de cette édition uniquement. Les chemins arbitraires, l’élargissement au dossier et les champs inconnus restent refusés. La capacité `album_decode_resume` permet de transmettre `skip_files`, une liste de chemins exacts déjà entièrement vérifiés dans le client. Ils doivent appartenir à cette édition, être uniques et laisser au moins un fichier à tester ; l’ordre des fichiers restants est conservé. Le corps de cette requête reste borné à 64 Kio pour accepter les chemins d’un rapport de progression. Le serveur ne reçoit aucun verdict conservé et n’enregistre aucun point de reprise ; sans cette liste, la tâche vérifie toute l’édition. Les routes habituelles de tâche et d’annulation donnent le résultat réel. La capacité `album_decode_test` annonce cette fonction. La capacité supplémentaire `album_decode_results` annonce le rapport JSON par fichier (version 1, `path` exact, `status: ok | no_hash | ko`, `verifier` et `message` éventuel). La capacité `album_decode_progress` ajoute des instantanés cumulatifs `partial_result` contenant uniquement les fichiers terminés, y compris après annulation. Un fichier interrompu n’a pas de verdict. Ces résultats temporaires restent bornés à 64 Kio et ne sont pas publiés dans les événements publics. Un rapport final de version 1 remplace le dernier instantané s’il couvre tous les fichiers sélectionnés dans l’ordre et reprend à l’identique les verdicts déjà publiés. Si le traitement se termine avec succès mais que le rapport est incomplet ou incohérent, la tâche renvoie `decode_report_incomplete`. Si le résultat final est tronqué, inexploitable ou omet ces verdicts, la tâche terminée conserve aussi le dernier instantané. Le moteur utilise `check --decode-test --json`, avec l’entrée Rust `flaccompagnon_core::decode::verify_flac_md5` du crate Analyse pour les FLAC ; les autres formats utilisent le décodeur existant. Aucun vérificateur externe `flac` n’est lancé et une corruption ne devient jamais un succès par repli. Un MD5 absent ne vaut pas un MD5 vérifié. Les fichiers audio, tags et conclusions CRC/analyses restent intacts. Les erreurs apparaissent par fichier et font échouer la tâche. HTTPS exige une session administrateur nominative. Un fichier exact encore catalogué qui disparaît avant son contrôle reçoit son propre verdict `ko`, sans empêcher la vérification des fichiers disponibles ni effacer leurs résultats. Une sélection qui n’appartient plus au catalogue reste soumise au refus habituel de portée.

Chaque rapport partiel accepté commence au premier fichier restant après les exclusions de reprise, puis ajoute les résultats consécutifs dans l’ordre des fichiers physiques du catalogue. Le serveur conserve le dernier rapport accepté si un nouveau rapport saute un fichier, change leur ordre ou modifie un résultat déjà publié.

L’admission des tâches fetch/scan et les routes de liste/lecture/annulation des tâches revérifient la session du compte après réception du corps, avant tout accès au registre. Les contrôles d’intégrité et EAC revérifient aussi la session après préparation de leur sélection dans le catalogue, juste avant l’enregistrement de la tâche. Une déconnexion, un changement de mot de passe/rôle ou la suppression du compte durant la réception ou cette préparation refuse l’action sans créer de tâche ni émettre d’événement de démarrage. Une tâche déjà acceptée avant déconnexion reste gérée par le serveur et n’est pas annulée implicitement.

### Préférences des spectrogrammes

La capacité `spectrogram_preferences_v1` accepte `drawing` dans une tâche `/spectrum` d’album ou dans un plan contenant une étape spectrum : `{width:1200,height:627,palette:"green",colors:[[106,130,52],[216,243,106]]}`. Les bornes sont vérifiées avant allocation ou décodage : chaque dimension de 64 à 8192, au plus 16 777 216 pixels hors marges, palette green/blue/amber/violet/custom, une à trois couleurs RGB. Les valeurs sont capturées dans le plan et transmises au même moteur de FlacCompagnon. Les autres étapes refusent ces options ; aucune mesure d’analyse ni donnée audio ne change. La fraîcheur tient compte de la source et du style explicite.
