# Activer l’administration locale

En HTTP local, l’administration permet de lancer scan/fetch et de gérer les comptes. Un [compte administrateur](accounts.md) utilise sa session. Les routes personnelles transitoires visent `local` et acceptent uniquement une session administrateur propriétaire de `local` ou le jeton de confiance de l’installation ; les autres administrateurs emploient `/api/me/v1` pour leurs propres données personnelles. Le jeton historique facultatif fonctionne aussi pour les tâches de l’installation. Sans comptes ni jeton, l’administration est désactivée. [HTTPS](remote.md) autorise ces opérations uniquement avec une session de compte administrateur courante ; le jeton historique reste limité à HTTP local.

## Configurer le jeton avant le démarrage

Choisissez un secret aléatoire ASCII privé d’au moins 32 caractères, placez-le dans `AEDE_ADMIN_TOKEN` dans l’environnement du serveur, puis démarrez Aède. Pour un service permanent, utilisez un secret protégé du gestionnaire de services. En session temporaire, vous pouvez saisir le secret sans l’afficher ni inscrire sa valeur dans l’historique :

```sh
read -r -s AEDE_ADMIN_TOKEN
export AEDE_ADMIN_TOKEN
aede serve
```

Saisir le secret puis Entrée. Cet exemple suppose bash/zsh et un environnement privé. Sans comptes, l’absence de jeton rend l’administration indisponible (404) ; un jeton configuré invalide empêche le démarrage. Définir la variable seulement chez le client ne change pas le serveur actif : redémarrer avec son environnement configuré.

Dans un autre terminal client local de confiance, définissez le même secret de manière protégée. Chaque requête envoie **un seul** en-tête :

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/collections' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

La valeur est substituée localement. Aucun secret dans une URL, du JavaScript public, un dépôt ou journal. Le jeton historique refuse toute Origin ; les sessions respectent la vérification d’origine locale commune. Aucune interface de connexion/cookies actuellement. Host/Origin peuvent être rejetés avant l’authentification.

## Règles du corps de requête

Pour JSON, envoyez `Content-Type: application/json` et un objet, pas un tableau/texte. Les noms utilisent `snake_case` ; champs inconnus et types incorrects produisent `400 invalid_body`. Corps limité à 16 Kio (64 Kio pour le [test de décodage d’album](jobs.md#post-apiadminv1check) et sa liste de fichiers terminés), reçu en une seconde maximum (`408 request_timeout` sinon). Un objet valide avec combinaisons/plages invalides produit `400 invalid_parameters`. Les opérations sans corps ne doivent pas recevoir d’objet JSON. En particulier, **scan sans corps** et **scan avec `{}`** choisissent volontairement deux modes différents.

Les lectures n’ont pas de corps. Les routes de tâches refusent les paramètres ; les routes personnelles n’acceptent que les sélecteurs/pagination documentés. Les GET personnels/de tâches acceptent aussi HEAD avec les mêmes authentification/validation, sans corps de réponse.

Les imports de documents, rapports et images, les confirmations de maintenance et les révocations de sessions avec corps exigent aussi un objet à champs nommés. Les tableaux positionnels sont refusés avant toute modification des magasins, visuels ou accès. Ces routes gardent leurs limites de taille, délais et codes d’erreur propres ; une enveloppe plus grande ne change pas la forme exigée. La révocation historique sans corps reste acceptée.

Les structures imbriquées documentées comme objets exigent également des champs nommés : filtres de maintenance, modifications de relations/vidéos, instantanés radio, modifications de tags de fichiers, détails des copies physiques, jours/créneaux parentaux, clés de services et paramètres de dessin. Les tableaux positionnels sont refusés avant toute écriture ou admission de tâche. Les listes de structures restent des tableaux d’objets ; les couleurs RVB restent des tableaux numériques. Les champs facultatifs conservent leur comportement documenté en cas d’absence ou de valeur nulle.

## Erreurs et permissions

`401 unauthorized` signale un Bearer absent/incorrect/répété, ou une Origin avec le jeton historique. Un compte `user` ou `auditor` reçoit `403 forbidden`. Sans comptes ni jeton, l’administration répond `404 not_found`. Les tâches utilisent les permissions du compte système serveur : dossiers scan/fetch sont des chemins de cet hôte et exigent un administrateur de confiance.

Le serveur ne change ni audio ni tags. Images/paroles et résultats d’analyse sont des fichiers dérivés pouvant demander des droits d’écriture. Les clés des services viennent par défaut de l’environnement serveur ; une tâche fetch administrative authentifiée peut utiliser des clés fournies pour cette tâche uniquement, sans modifier la configuration de l’installation (voir [les tâches fetch](jobs.md)). Les routes personnelles administratives gardent `local` ; `/api/me/v1` utilise le propriétaire de la session. Aucune requête ne peut choisir un autre propriétaire.

Suite : [Tâches scan/fetch et annulation](jobs.md) ou [Données personnelles](personal.md). Le [guide d’exploitation](../../operating.md) couvre les permissions de service et les sauvegardes.

## Importer un rapport FlacCompagnon

`POST /api/admin/v1/analysis/import` accepte `{"report":"<document JSON>"}` d’un administrateur et conserve les mesures dans Aède. L’import ordinaire ne copie aucun fichier. Le texte du rapport est limité à 16 Mio, l’enveloppe JSON au double plus 1 Kio, et le délai d’envoi à 20 secondes. La réponse donne les compteurs `matched`, `moved`, `waiting`, `stale` et `older`.

La capacité `analysis_import_archive_v1` permet d’ajouter `archive_for`, référence de l’album affiché, pour demander explicitement une copie dans la CDthèque. Tous les fichiers doivent correspondre sans ambiguïté à des fichiers actuels du catalogue, dont l’album sélectionné. Un seul album est archivé dans son dossier ; plusieurs albums exigent un même artiste principal et un dossier parent commun situé sous un dossier surveillé. Le chemin est choisi dans le catalogue, jamais dans le champ `root` du rapport. Des rapports lisibles dans les dossiers artiste, album ou disque concernés empêchent une copie supplémentaire s’ils couvrent tous les fichiers actuels de l’envoi. Les résultats périmés, en échec ou tronqués ne comptent pas. Aucun fichier ou lien existant n’est remplacé. Une portée ambiguë produit `400 analysis_archive_scope` ; un dossier inaccessible ou une destination occupée produit `409 analysis_archive_failed` avant publication des conclusions importées.

La réponse ajoute `archived: true` si une copie a été créée, `false` si un rapport était déjà présent et `null` pour l’import ordinaire. La copie utilise `FlacCompagnon-import.json` ou un nom numéroté si un rapport incomplet occupe déjà ce nom. Elle conserve les octets du document original et ne nécessite pas de liens physiques. L’envoi ne fournit pas la date du rapport source : la copie garde une date de repli inconnue (date de modification à l’époque Unix), pour ne pas promouvoir un ancien résultat au prochain scan. Les dates explicites de chaque mesure gardent leur priorité. Une interruption du processus pendant la création exclusive peut laisser un JSON incomplet, refusé par le parseur ; il ne s’agit ni d’un instantané du système de fichiers ni d’une transaction entre fichiers. Voir [les analyses importées](../../imported-analyses.md).

La capacité `analysis_import_status_v1` permet aux administrateurs de lire `GET /api/admin/v1/analysis/import?ref=<album>`. Le booléen `report_present` confirme que tous les fichiers de l’album ont un résultat actuel et réussi dans les mêmes dossiers artiste, album et disque. La recherche ignore les dossiers voisins absents ou exclus. Cette lecture n’importe aucune donnée et n’ajoute aucun chemin à la référence de l’album. Une capacité absente signifie que l’état est inconnu, pas qu’aucun rapport n’existe.

Si l’album sélectionné ou son volume est absent d’un emplacement surveillé, la requête réussit avec `folder_available: false` et `report_present: false`. Désactivez l’import pour cet album jusqu’au retour du dossier, puis actualisez la fiche pour vérifier sa disponibilité. Les anciens serveurs peuvent omettre `folder_available`. La valeur `true` ne garantit aucun droit d’écriture. L’archivage vérifie à nouveau la destination. Les albums exclus ou hors périmètre et les autres erreurs de lecture restent des échecs.

Un rapport exclu individuellement ne compte pas dans la couverture. Si un nom de fichier d’archive est exclu, Aède choisit un nom numéroté disponible. L’import préserve les verdicts d’intégrité et les empreintes des fichiers, y compris ceux de versions antérieures. Aède prépare les conclusions mises à jour avant de copier le rapport dans le dossier musical. Si cette préparation échoue, aucune archive n’est créée. Les conclusions préparées sont publiées après la réussite de la copie demandée.


La génération M3U accepte `m3u_scope: "album" | "artist" | "both"` si `steps` contient `m3u`. Sans cette option, seuls les dossiers Album sont traités. Le serveur annonce `generation_m3u_scope` pour permettre ce choix au lancement. Les fichiers vont dans les dossiers de la bibliothèque du serveur sélectionné, pas dans les téléchargements du client. Les autres M3U existants sont conservés.
