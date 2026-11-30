# Administration de la bibliothèque

La capacité optionnelle `library_tools_v1` expose les opérations existantes de la CLI et du cœur Aède. L’administration doit être activée ; utilisateurs ordinaires et auditeurs reçoivent 403. En HTTPS, un compte administrateur nommé et toujours autorisé est nécessaire. Aucun parcours de fiche ne lance de téléchargement ni de modification des fichiers audio.

| Route | Opération |
| --- | --- |
| `GET /api/admin/v1/library-tools/credits` | Crédits d’un `ref` exact d’enregistrement, œuvre ou édition ; `offset` facultatif. Réponse `{reference,revision,total,offset,size:200,items}`. |
| `POST /api/admin/v1/library-tools/credits` | `action:add`, `reference`, `artist`, `role`, `artist_mbid` et `instrument` facultatifs, dernière `revision` ; ou `action:exclude`, `id` complet, `excluded` booléen et `revision`. |
| `GET /api/admin/v1/library-tools/artist-merges` | Révision et règles `{spelling,filed_as,pending_scan}`. |
| `POST /api/admin/v1/library-tools/artist-merges` | `action:set`, `spelling`, `filed_as`, `revision` ; ou `action:remove`, `spelling`, `revision`. |
| `GET /api/admin/v1/library-tools/documents` | `kind` choisi ci-dessous ; renvoie `{filename,document}`. |
| `POST /api/admin/v1/library-tools/documents` | `kind`, texte `document`, `apply:false` par défaut : aperçu sans écriture avec `revision,document_revision,summary,applied,reconnect_required`. |
| Même POST pour appliquer | Document identique, `apply:true`, les deux révisions et le même choix de conservation de l’accès local. |

Les corrections de crédits utilisent `aede-core::credit_edit`, également appelé par la CLI. Une exclusion conserve la source ; `excluded:false` rétablit le crédit. Les crédits lus dans les tags ne sont pas modifiables ici. Les pistes contenues dans une image utilisent leur sélection exacte plutôt que le chemin commun du conteneur ; une identification ultérieure ne duplique pas le crédit conservé. Le regroupement de variantes utilise `aede-core::artist_merge`, refuse deux identités MusicBrainz connues différentes et prend effet au prochain scan explicite. Ces règles communes à l’installation sont distinctes des alias d’affichage.

## Documents et consentement

Les formats sont `backup` (archive complète `.aede`), `catalog` (structure JSON), `graph` (graphe JSON attribué et données privées du seul compte demandeur), `albums` et `tracks` (CSV brut), `sources` (faits retenus), `rules` (décisions portables) et `source_template` (modèle de faits manuels artistes/éditions). Seuls `backup`, `sources` et `rules` peuvent être importés. Les CSV contiennent les valeurs originales ; si nécessaire, importez leurs cellules comme texte dans un tableur.

L’import des sources fusionne les faits et décisions par la fonction commune à la CLI. Les règles comprennent les faits manuels, décisions de correspondance et d’exclusion, annotations de liens, collections, éditions écartées et choix de classement des artistes. Elles excluent l’historique d’écoute et les préférences d’interface. Les éléments privés importés sont rattachés au compte destinataire ; les choix communs de classement gardent le propriétaire utilisé par le scan. Aucun tag de fichier audio n’est modifié.

La taille du document original est limitée à 64 Mio ; l’enveloppe JSON possède aussi une borne et un délai de réception de 30 secondes. Les révisions lient le format, le choix de conservation de l’administrateur géré et les magasins concernés. Ce sont des contrôles de concurrence, pas des signatures ou des secrets. Un aperçu de sources ou de règles tient compte des données concernées ; une écoute sans rapport ne l’invalide pas. Une restauration complète surveille les sept magasins : après une modification, il faut refaire l’aperçu. Une révision périmée renvoie 409 `library_tools_changed`, un contenu refusé 400 `library_tools_refused`, un défaut de stockage 500 `library_tools_unavailable`.

Phémios utilise des dialogues natifs et conserve le texte immuable côté natif. Les archives, chemins et vérificateurs de mots de passe ne transitent pas dans le WebView ; son interface générique refuse cette route. L’interface reçoit seulement un résumé borné et un ticket opaque. Le consentement est lié à la source, à la connexion exacte et au document choisi, expire après quinze minutes et se consomme une seule fois. Annuler retire cet aperçu. Les exports refusent les noms des magasins actifs. Une archive importée doit être un fichier ordinaire privé sous Unix.

## Restauration

L’archive complète contient le catalogue JSON ou SQLite faisant autorité, analyses, données personnelles, sources, comptes, contrôle parental, références d’intégrité et photos gérées de la collection physique. Les autres visuels, paroles, fichiers audio et vidéos doivent être sauvegardés séparément. Les abonnements podcasts et articles enregistrés de Phémios relèvent de son export distinct des préférences. L’export complet refuse tout magasin existant illisible avec 500 `library_tools_unavailable`, sans omission silencieuse. Lors de la restauration, les parties absentes ou illisibles préservent les données actuelles. Les destinations sont vérifiées avant l’écriture. La restauration refuse lecture PCM/DSD, lecture réseau, scan ou tâche active avec 409 `library_restore_busy` ; il faut les arrêter.

Les publications sont atomiques fichier par fichier, sans transaction globale sur les sept magasins. Une interruption peut nécessiter de terminer la restauration. Cette limite s’applique également à l’import de règles sur deux magasins.

Restaurer les comptes révoque les clés restaurées et renouvelle l’époque des sessions : les clients doivent se reconnecter. `preserve_local_admin:true` est réservé à l’opérateur technique et conserve l’administrateur initial propriétaire de `local` actuellement enregistré, y compris après initialisation de ses identifiants personnels. Il conserve son accès géré par cette installation pour permettre le redémarrage du moteur local, restaure les autres comptes fournis et l’indique dans `managed_principal_preserved`. Les anciens jetons de session ne sont pas conservés.

## AcoustID

La capacité `source_review_acoustid` ajoute les propositions AcoustID à la consultation et aux décisions accepter/refuser/annuler existantes, avec les mêmes révisions exactes. `provider:acoustid` distingue leur origine. Leur lien vise l’enregistrement MusicBrainz proposé ; aucune adresse AcoustID n’est inventée. Ni calcul d’empreinte ni recherche externe ne sont déclenchés : ces opérations gardent leurs tâches explicites.

Un identifiant d’artiste facultatif accepte un UUID ou un lien de fiche artiste MusicBrainz, normalisé en UUID minuscule. Le contrôle porte sur la forme, sans requête réseau pour vérifier l’identité. Un lien d’enregistrement ou d’édition est refusé avec `credit_artist_mbid_invalid`. Le drapeau facultatif `removable:true` indique qu’un crédit manuel peut être effacé définitivement par `action:remove`, avec son `id` complet et la `revision` courante. Son exclusion est aussi retirée ; les crédits d’autres périmètres et les preuves des fournisseurs restent intacts. L’exclusion et le rétablissement des crédits externes restent réversibles.

## Intégrité globale, doublons et oubli sélectif

Dans Diagnostic, « Intégrité des fichiers » établit les références manquantes, relit tous les fichiers ou reprend un contrôle interrompu. Le premier calcul constitue une référence, pas une preuve d’un fichier sain. Les différences ne remplacent jamais cette référence. Une reprise relit aussi les fichiers modifiés pendant l’arrêt d’une création de références. Les résultats distinguent absence, illisibilité et volume indisponible ; leur date et leur actualité restent visibles. Les pistes exclues de la lecture sont contrôlées aussi.

L’option PCM compare les échantillons entiers originaux des FLAC/WAV 16/24/32 bits mono/stéréo, sans DSP. « Doublons de la bibliothèque » sépare fichiers identiques, audio PCM identique et empreintes Chromaprint communes. Une empreinte acoustique n’est pas une preuve bit à bit ; elle n’hérite pas de la date d’un contrôle SHA-256 plus récent. Aucune suppression de musique n’est proposée.

La sauvegarde version 5 inclut `integrity.json` et les références d’anciens contrôles EAC. Une ancienne sauvegarde sans cette partie laisse les références actuelles intactes. Une restauration explicite de références rend les anciens résultats EAC incompatibles obsolètes ; ils ne peuvent plus bloquer une nouvelle sauvegarde. Les contrôles globaux, les vérifications EAC et la restauration partagent un verrou de travail entre processus : ils ne peuvent pas se chevaucher, même entre la CLI et le serveur. Sauvegardez aussi la musique séparément.

L’administration propose l’oubli sélectif des enrichissements/décisions ou des analyses importées, éventuellement limitées à celles en attente et à une source. L’aperçu paginé liste précisément les éléments concernés avant confirmation. Une modification des données ou du filtre invalide la confirmation. Les fichiers audio, rapports originaux, annotations personnelles et références d’intégrité sont conservés. Un scan est nécessaire après l’oubli d’une source ; un enrichissement ultérieur peut la récupérer de nouveau. Voir le [contrat HTTP et ses limites](../../server/library-tools.md).

Contrats administrateur : `GET`/`POST /api/admin/v1/library-tools/integrity`, `GET /api/admin/v1/library-tools/integrity/duplicates` et `GET`/`POST /api/admin/v1/library-tools/forget`. Les paramètres, révisions et limites sont décrits dans le guide anglais lié ci-dessus.

Les exports et imports de type `backup` exigent désormais le jeton de l’opérateur technique de l’installation. Une session de compte, même administrateur, reçoit 403 et utilise les [sauvegardes personnelles](personal.md#sauvegardes-personnelles). Phémios retire la sauvegarde globale de son interface et de son transfert natif. L’option technique `preserve_local_admin:true` conserve l’administrateur local actuellement enregistré, sans donner accès aux archives globales à une session de compte.

## Édition vérifiée des tags des fichiers

Cette exception explicite aux opérations ordinaires en lecture seule exige une session d’administrateur nommé et toujours valide. Les jetons techniques/de démarrage et les autres rôles sont refusés. Les capacités `file_tags_review_v1`, `file_tags_videos_v1` et `file_tags_cache_v1` annoncent le contrat de base ; les propositions externes exigent aussi la fonctionnalité de compilation `fetch`.

| Route POST | Requête et résultat |
| --- | --- |
| `/api/admin/v1/file-tags/read` | `references` : 1 à 256 références exactes de pistes du catalogue ou de vidéos d’album. Renvoie les tags réels, les clés étendues admises, la révision SHA-256 et le besoin d’approbation. `cached:true` fournit un aperçu du catalogue avec révision nulle : il ne peut pas autoriser une écriture. |
| `/api/admin/v1/file-tags/write` | `confirmed:true`, `changes` avec `reference`, `revision` d’origine et `fields` modifiés. Les valeurs sont des tableaux de textes ; un tableau vide efface un champ. Un autre administrateur fournit le mot de passe de l’administrateur initial dans `approval_password`, pour chaque lot. |
| `/api/admin/v1/file-tags/musicbrainz` | `release_id` d’une édition précise ; renvoie des propositions par disque/piste sans écrire les fichiers. |
| `/api/admin/v1/file-tags/identify` | `operation:analyze` et une `reference` exacte, ou `operation:editions` avec `recording_id` et `offset` facultatif. Renvoie des correspondances acoustiques liées à la révision réelle du fichier, ou jusqu’à 25 éditions avec `next_offset`. |

Les corps JSON de lecture/écriture sont limités à 1 Mio ; les propositions externes conservent la limite ordinaire de 16 Kio. Aucun chemin de fichier ni paramètre d’URL n’est accepté. Seuls les fichiers réguliers complets admis sous une racine suivie peuvent être modifiés ; les conteneurs non pris en charge, images et sources CUE partagées sont refusés. L’identification utilise le `fpcalc` borné du serveur : seules l’empreinte et la durée sont transmises à AcoustID, jamais l’audio. La clé privée ne figure ni dans les réponses ni dans les arguments du programme. Phémios transmet sa clé protégée uniquement à son moteur local lors d’une analyse explicite ; un serveur distant utilise sa propre configuration.

Avant confirmation, le client relit les fichiers et présente les différences d’origine/proposées. Le serveur vérifie de nouveau révisions SHA-256 et autorisations, prépare toutes les modifications, contrôle la conservation des données audio/vidéo encodées et sauvegarde les originaux exacts ainsi que les informations de récupération avant remplacement atomique. Un lot peut réussir partiellement : conserver les réussites confirmées et recharger les fichiers incertains avant une nouvelle validation. Une écriture soumise ne doit jamais être relancée automatiquement. Les sauvegardes des originaux sont des données privées de l’installation, distinctes de l’export personnel ; l’atomicité s’applique à chaque fichier, pas au lot entier. Le MCP prépare seulement des brouillons, sans écriture ni approbation par mot de passe. Voir le [contrat complet et les limites de récupération](../../design/file-tag-editing.md).
