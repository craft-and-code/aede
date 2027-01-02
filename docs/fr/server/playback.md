# Lecture PCM authentifiée v1

Les messages de format PCM ajoutent `source_precision: {"bit_depth": 24, "floating": false}`, issu des propriétés de la source admise. Une précision inconnue vaut `null` ; `floating` reconnaît les codecs `pcm_float`, `fl32` et `fl64` d’origine, et non la représentation de calcul float64 du DSP. Le booléen optionnel `lossless` distingue une précision sans perte inconnue de celle d’un décodeur avec perte ; les transports TV entiers refusent les sources sans perte de précision non établie. Ces faits ne certifient pas la sortie physique du récepteur. Un client utilisant un codec entier doit refuser une précision source connue qu’il ne peut pas conserver. Les contrats de transport entier original et DoP sont inchangés.

Les comptes supervisés suivent aussi les [règles parentales et réservations PCM courtes](parental.md#écoute-contrôlée) ; un transport original ne peut pas remplacer leur lecture contrôlée.

`GET /api/me/v1/playback` passe en WebSocket pour une piste actuelle du catalogue ou une file finie dont l’ordre est explicite. Fournissez exactement un en-tête `Authorization: Bearer <session>`, en WS sur HTTP local ou WSS sur [HTTPS](remote.md). Seuls `user` et `admin` peuvent lire, car la lecture écrit l’historique privé ; un `auditor` reçoit `403 forbidden`. Le jeton administratif historique n’authentifie pas cette route, même localement. Aucun paramètre d’URL n’est accepté.

Ce contrat vise les clients natifs. Le client possède sa sortie audio, son horloge et son compteur de consommation. Aède n’ouvre pas de périphérique audio sur le serveur, ne fournit pas d’interface de lecteur, n’accepte pas de chemin arbitraire et n’implémente pas Subsonic ici. Un WebSocket de navigateur ne permet pas de définir directement cet en-tête Bearer ; connexion et transport de navigateur restent à concevoir.

La lecture PCM native et les transferts audio originaux partagent quatre places audio. Les images disposent de quatre places distinctes communes aux routes natives et Subsonic ; des pochettes en cours de transfert ne provoquent donc pas de `playback_busy`. Les sélections publiques/personnelles avant Play, y compris les listes M3U et les dossiers, ainsi que la préparation des profils DSP attendent jusqu’à deux secondes une place parmi deux travailleurs réservés à la préparation audio, indépendants de la navigation et du calcul des formes d’onde. Ce délai borne l’admission, pas les accès au disque ; l’annulation retire une demande en attente et l’arrêt du serveur est prioritaire. Le permis reste détenu par un travailleur déjà lancé jusqu’à sa fin, même si le client se déconnecte. Les autres opérations personnelles conservent leur admission existante. En HTTPS, y compris pour le moteur local du bureau, ces routes audio bornées conservent aussi leur admission propre au lieu de partager le budget HTTP ordinaire ; le délai de réponse de quinze secondes et les contrôles d’origine et de compte restent applicables.

La préparation native « sans traitement » peut demander la fréquence d’origine par `GET /api/v1/track?ref=...` avec exactement un en-tête `X-Aede-Playback-Preparation: 1`. Cette lecture rejoint la même admission FIFO de deux secondes réservée à la préparation audio ; les autres lectures de détail conservent leur admission ordinaire. L’indication exige une référence de piste exacte et conserve la même réponse JSON. Un sélecteur par nom, un autre type d’entité, une valeur différente ou un en-tête répété sont refusés. Un ancien moteur peut ignorer cette indication d’ordonnancement sans changer la forme des métadonnées.

La sélection authentifiée avant Play lit un instantané du catalogue et du compte sous un verrou partagé, sans charger au préalable une deuxième copie dans le serveur. La préparation des profils DSP d’album utilise aussi un verrou de lecture partagé. Avec un catalogue SQLite non chargé, le démarrage et la reprise ordinaires utilisent l’index pour retrouver les pistes sélectionnées et l’identité de leurs albums, puis retiennent les analyses des seuls fichiers concernés. Si le catalogue est déjà en mémoire, la lecture réutilise ses analyses chargées. La préparation d’un album entier et la lecture supervisée vérifient toujours tous les membres et les règles concernés avant de lancer l’audio.

## Démarrage et format

Envoyez un objet JSON texte dans les dix secondes suivant le passage en WebSocket :

```json
{"type":"start","track":"track:…","normalize":"track","bass":0,"treble":0}
```

Copiez `track` depuis la référence stable d’une réponse du catalogue. Champs inconnus, champs répétés (y compris dans les objets imbriqués des corrections de canaux source), types de messages non documentés et commandes binaires sont refusés. L’extension interactive ci-dessous définit aussi un `resume` initial et des commandes pendant la lecture. Réglages facultatifs :

| Champ | Valeurs et défaut |
| --- | --- |
| `normalize` | `off`, `track` ou `album` ; défaut `track`. |
| `sample_rate` | Entier 8000–384000 Hz. Omettre utilise la première fréquence décodée, plafonnée à 384000 Hz. La fréquence choisie reste fixe pour toute la file. |
| `bass`, `treble` | Nombres finis de −12 à +12 dB ; zéro par défaut, avec bypass à plat. |

Le serveur ouvre le fichier ordinaire du catalogue actuel et vérifie taille/date précise autour du décodage et avant publication de l’historique. Source modifiée et ancien catalogue sans date précise demandent un nouveau scan. Les chemins de source du catalogue doivent être absolus et sans remontée vers un dossier parent (`..`) ; les chemins mal formés sont refusés plutôt que résolus depuis le dossier de travail du serveur. Liens de source et dispositions multicanaux inconnues sont refusés. Fichiers audio et tags ne sont jamais réécrits.

Pour un FLAC dont STREAMINFO contient un MD5 non nul, atteindre la fin décodée vérifie aussi le PCM entier complet contre cette empreinte, avant conversion en flottants, normalisation, mélange de canaux ou autre DSP. Une différence arrête la lecture avec `decode_failed`, sans `eof` réussi ni `track_end` pour l’occurrence en échec. Du PCM peut déjà avoir atteint le client : les confirmations acceptées peuvent encore produire une écoute incomplète. Les occurrences précédentes terminées et entièrement confirmées sont conservées ; les pistes suivantes ne démarrent pas. Un FLAC sans empreinte reste lisible, mais aucune vérification MD5 n’est annoncée. Fermer avant la fin décodée ne permet pas d’établir l’empreinte complète. Ce contrôle concerne le contenu décodé de la source encodée, pas son identité ni la sortie physique du client, et ne remplace pas les vérifications d’identité de source.

Le premier message texte réussi décrit le format transmis :

```json
{"type":"format","track":"track:…","encoding":"f32le","sample_rate":48000,"channels":2,"duration_ms":180000,"max_unacknowledged_frames":48000}
```

Le message `format` précise `channel_mask` lorsque le décodeur indique un canal mono central explicite. Le client peut ainsi conserver sa position sur une sortie multicanale ou le répartir sur les deux canaux avant en stéréo. Le mode explicite `native_channels: true` transmet aussi les masques multicanaux reconnus. Il est réservé à une piste interactive et refuse les ajouts à la file pendant la lecture. Les modes `native_channels: true`, `client_dsp: true` et `album_dsp: "client"` conservent la fréquence décodée, même au-delà du plafond de 384 kHz du mode PCM ordinaire. Le client doit vérifier que sa sortie accepte cette fréquence.

`duration_ms` est la durée du catalogue ou `null`, pas un nombre de trames garanti. La disposition décodée est mono ou stéréo ; les sources multicanaux reconnues utilisent le mélange stéréo partagé, sans LFE. Le traitement emploie `PcmSession` : conversion de fréquence facultative, gain fixe de normalisation, tonalité/marge puis garde finale des échantillons. La politique partagée de gain disponible réutilise tags et mesures de piste existantes ; ce transport ne mesure pas de nouvelle sonie. Le mode album examine le programme complet demandé pour utiliser les tags d’album disponibles ou un cache correspondant exactement à son ordre ; sinon, il conserve le niveau décodé, sans remplacer une mesure d’album absente par la sonie de piste. Pour la demande initiale d’une seule piste, le programme reste cet unique chemin. La préparation en mode album peut examiner tous les fichiers demandés avant le premier message de format. Le traitement ne garantit ni bit-perfect ni plafond physique de crête vraie. Le client devrait afficher les réglages choisis plutôt que présenter le PCM traité comme le fichier encodé original.

## Préparation native explicite du niveau d’album

La connexion annonce `native_album_normalization: true`. Un client natif compatible peut ajouter `prepare_album_normalization: true` à un démarrage PCM d’une seule piste avec `client_dsp: true` et `normalize: "album"`. `tracks`, profils sauvegardés et transports de bits originaux refusent cette option. Le serveur résout l’édition complète du catalogue dans son ordre canonique, même si la voix demandée n’en joue qu’une piste ; une piste sans album constitue son propre programme. Tout membre interdit, absent ou modifié fait refuser la préparation complète. Les sources admises par le décodeur d’écoute existant emploient son rendu mono/stéréo, avec son downmix canonique des dispositions multicanales nommées. Sélections SACD et fréquences d’écoute DSD conservent leurs coordonnées et politiques exactes. Les membres encodés d’images de données restent refusés par cette option, selon leur sélection typée et sans déduire le format de l’extension.

Pour un album APE/CUE, la préparation vérifie sur disque les limites de chaque piste avant d’envoyer le PCM, y compris lors de la réutilisation d’une mesure. Une modification des limites d’une piste renvoie `source_changed`. Les changements de titre restent admis lorsque les limites sont identiques.

Un worker réservé prépare le gain avant tout `format` ou PCM, hors verrous du catalogue et du store. Il préfère la preuve d’album FlacCompagnon actuelle, puis les tags complets ou le cache Aède actuel ; sinon, décodeur source et mesureur partagés mesurent le programme entier avec les sélections et politiques ALAC/DSD capturées. Un gain fixe est ensuite appliqué à chaque voix de cet album. La méthode de cache dérivé 7 expire les anciennes mesures Aède, dont les captures indisponibles en canaux surround originaux, et conserve les rapports FC attribués. Le champ de cache `listening_stereo` distingue les programmes d’écoute des captures originales ; leurs recherches et remplacements restent séparés, y compris les résultats silencieux indisponibles. Les LUFS de pistes ne sont jamais moyennées ou substituées. Fichiers/tags et historique d’écoute restent inchangés pendant la préparation.

En sortie native multicanale, LUFS du rendu d’écoute stéréo et crête des canaux originaux restent distincts. Le programme complet prend le maximum des crêtes FC originales actuelles seulement si chaque membre et chaque politique de décodage admettent ce périmètre. Preuve manquante, sélection SACD/DSD ou disposition ALAC supposée laissent la crête originale inconnue pour tout l’album : la garde partagée suppose alors le plein niveau et peut borner une amplification demandée à zéro. Une crête de downmix ne devient jamais une crête native mesurée. L’objet facultatif `format.album_normalization` expose `reference: "listening_stereo"`, `peak_scope` (`listening_stereo`, `original_programme` ou `unknown_original_programme`), `peak_measured`, `source` et `applied_gain_db` ; `pcm_peak` reste absent si la crête originale est inconnue. Ces contrôles logiciels ne qualifient pas physiquement la crête vraie multicanale.

Le flux volontaire peut envoyer `{"type":"preparing","stage":"album_normalization"}` avant `format`, au plus une fois par seconde d’avancement source réel ; en interactif, `epoch` et `revision` s’ajoutent. Le client reste en connexion et affiche « Préparation du niveau sonore de l’album… ». Ces seuls progrès renouvellent le délai d’inactivité source de dix secondes ; ni ping ni attente d’un writer ne le prolongent. La préparation est limitée globalement à cinq minutes. Stop avec zéro trame consommée est accepté avant le format interactif ; déconnexion, révocation et arrêt serveur annulent entre blocs source. L’annulation retire aussi une sélection de programme en attente et libère son instantané du catalogue sans attendre le démarrage du worker de sélection. Le worker réel de préparation conserve son permis jusqu’à sa fin ; un appel système/décodeur déjà engagé ne peut pas être interrompu de force. Sans cette option, le contrat de transport ci-dessus conserve sa politique de réutilisation seule.

La capacité additive `native_album_normalization_reuse: true` autorise `measure_album_normalization: false` avec `prepare_album_normalization: true`. Le même programme complet est résolu pour réutiliser les preuves FC actuelles, les tags d’album et le cache du programme d’écoute, sans décoder les échantillons, créer de mesureur ou publier de mesure. Une preuve absente ou périmée conserve le niveau décodé. Les contrôles de composition, d’autorisation, de politique du décodeur, de fraîcheur et d’identité restent obligatoires. `true` autorise le calcul complet de secours existant ; omettre ce nouveau champ conserve le comportement antérieur de l’option explicite. Ce champ booléen non nul est refusé hors de la préparation album, notamment sur les transports PCM entier et DoP. Un client configuré par défaut pour réutiliser les mesures ne doit pas demander un calcul à un serveur ancien sans cette capacité.

## Audio et confirmations

Chaque message binaire contient des trames complètes entrelacées en IEEE 754 petit-boutiste, au plus 32 Kio. Le serveur annonce `pcm_f64_v1` ; un démarrage ou une reprise avec `pcm_encoding: "f64le"` reçoit `format.encoding: "f64le"`, soit `channels × 8` octets par trame. Le décodage ordinaire et le DSP restent en float64 jusqu’à ce transport. Sans encodage explicite, le format historique reste `f32le` (`channels × 4` octets par trame), converti à la frontière réseau pour les anciens clients. Les encodages entiers originaux et DoP restent distincts. Conservez ordre et alignement des canaux. Les frontières de messages n’ont aucun sens musical.

Les échantillons flottants doivent rester finis dans l’encodage négocié. Une valeur float64 qui devient infinie à la conversion en float32 arrête le flux avec `processing_failed` avant l’envoi du bloc concerné ou une fin réussie. La marge finie au-delà de 1 reste disponible avec `client_dsp` ; demander `f64le` conserve les valeurs finies plus larges, sans écrêtage silencieux ni changement de l’encodage demandé.

Le client confirme cumulativement les trames seulement après leur consommation par sa sortie :

```json
{"type":"ack","frames":4096}
```

`frames` est un entier positif ou nul, jamais décroissant et jamais supérieur aux trames déjà reçues. Répéter une confirmation ne compte pas une seconde écoute et ne maintient pas un flux bloqué. Aède autorise au plus une seconde de PCM envoyé mais non confirmé, indiquée par `max_unacknowledged_frames` ; la production attend lorsque cette fenêtre est pleine. Une confirmation valide croissante compte comme activité authentifiée du client ; envois serveur et ping/pong ne prolongent pas l’inactivité de session. Expiration absolue et révocation restent applicables.

À la fin du décodage, le serveur envoie :

```json
{"type":"eof","frames":8640000}
```

Le total inclut la fin du convertisseur. Consommez/confirmez toutes les trames restantes, puis attendez la confirmation de sauvegarde de l’historique :

```json
{"type":"recorded","ms_played":180000,"completed":true}
```

Le serveur ferme ensuite la connexion. Une écoute vide ou inférieure à une milliseconde ferme sans message `recorded`, puisqu’elle n’enregistre aucun historique. La demande `track` conserve ce cycle d’une piste. Pour enchaîner sans reconnexion, utilisez l’extension de file finie ci-dessous. Déplacement, édition de la suite future et reprise persistante demandent l’extension interactive facultative distincte ; les commandes serveur de répétition/aléatoire restent indisponibles.

## File finie et enchaînement continu

Envoyez `tracks` à la place de `track` pour utiliser cette extension :

```json
{"type":"start","tracks":["track:…","track:…"],"normalize":"off","sample_rate":48000,"bass":0,"treble":0}
```

Il faut exactement l’un des deux champs `track` et `tracks`. `tracks` contient de 1 à 64 références actuelles du catalogue, dans l’ordre de lecture ; le message entier reste limité à 4 Kio. Les références sont résolues avant la production ; chemins arbitraires et références indisponibles sont refusés. Une référence répétée représente une occurrence volontaire distincte. Les réglages concernent toute la file ; ce mode fini historique ne la réordonne pas et ne la conserve pas après la session.

Le premier `format` contient en plus `index: 0` et `start_frame: 0`. Le mode file transmet ces repères pour chaque occurrence, numérotée à partir de zéro :

```json
{"type":"track","index":0,"track":"track:…","start_frame":0,"duration_ms":180000}
{"type":"track_end","index":0,"track":"track:…","end_frame":8640000}
```

Les frontières décrivent la chronologie cumulative du PCM traité, y compris les trames retardées du convertisseur. `track` précède le premier PCM de l’occurrence ; `track_end` suit son dernier PCM. La durée du catalogue reste indicative. Les blocs binaires restent alignés sur des trames complètes et les confirmations ne repartent jamais de zéro entre les morceaux. Un repère annonce une position dans le flux en attente, pas que la sortie audio l’a déjà atteinte. Affichez la piste active à partir de ces frontières et de la consommation réelle.

Les transitions naturelles compatibles conservent le même `PcmSession`, convertisseur de fréquence et filtres de tonalité ; le convertisseur n’est vidé qu’à la fin du groupe compatible. Aucun silence n’est ajouté et aucune confirmation aller-retour n’est attendue à ces transitions. Un changement de format source termine l’ancien groupe et démarre un nouveau traitement ; la continuité des échantillons n’est alors pas garantie. La fréquence de sortie reste fixe. Si la sortie passe de mono à stéréo ou inversement, le serveur attend la confirmation des dernières trames de l’ancien format, puis transmet un nouveau `format` avec `index` et `start_frame` cumulatif. Consommez l’ancien format avant de reconfigurer la sortie, en conservant le compteur global de confirmation.

Il n’y a qu’un `eof` final pour toute la file. Après l’avoir entièrement consommé et confirmé, attendez un `recorded` pour chaque occurrence sauvegardée ; ces confirmations comportent en plus `index` et `track`. Une occurrence de moins d’une milliseconde ne produit pas d’historique. Gardez la sortie audio du client ouverte entre pistes compatibles et prévoyez un tampon borné avec une marge suffisante. Un PCM serveur continu ne garantit pas l’absence de coupure dans un périphérique client ou sur une machine surchargée.

## Files interactives, déplacement et reprise persistante

L’extension interactive est facultative. Les demandes historiques d’une seule piste ou d’une file finie gardent leurs messages et compteurs cumulatifs. Pour activer les commandes, ajoutez `interactive: true` à `start` ; ce mode utilise les règles de file même avec un seul `track` :

```json
{"type":"start","tracks":["track:…","track:…"],"interactive":true,"profile":"desktop","normalize":"off"}
```

`profile` est facultatif et active un point de reprise privé persistant. Il contient 1 à 64 lettres ASCII, chiffres, tirets bas ou tirets. Sans lui, la file interactive reste temporaire. `profile` est accepté uniquement en mode interactif. Un seul socket actif peut posséder un même compte/profil ; un autre reçoit `state_conflict`, tandis que les profils distincts restent indépendants. Un profil appartient au compte authentifié ; ce n’est ni un nom de compte ni une playlist partagée. Une référence de piste peut se répéter, avec un identifiant stable d’occurrence distinct pour chaque entrée de file.

Les messages interactifs indiquent une génération de sortie `epoch` et une `revision` de file. Chaque connexion commence à la génération 0 ; un nouveau profil commence à la révision 1, tandis qu’un profil réutilisé/repris augmente sa révision sauvegardée. Le message initial `queue` donne la file, la révision, l’occurrence actuelle et la position source de référence :

```json
{"type":"queue","epoch":0,"revision":1,"items":[{"occurrence":1,"track":"track:…"},{"occurrence":2,"track":"track:…"}],"current_occurrence":1,"position_ms":0}
```

Conservez ces identifiants d’occurrence, sans les déduire de l’index de file ou de la référence de piste. Les messages interactifs `format`, `track`, `track_end` et `eof` portent aussi `epoch`/`revision` ; les messages liés à une occurrence portent en plus `occurrence`. `format` et `track` portent `position_ms`, le décalage source du nouveau segment. Les confirmations incluent la génération actuelle ; leur compteur de trames est cumulatif **dans cette génération** :

```json
{"type":"ack","epoch":0,"frames":4096}
```

En PCM entier interactif, chaque message `format` conserve l’identifiant `occurrence` de la file. Les champs `index` et `start_frame` commencent à zéro dans la nouvelle génération. Le décalage source exact figure dans `integer_pcm.first_source_frame`. Après avoir décodé le préfixe à ignorer, le serveur revérifie l’identité du fichier avant d’envoyer le nouveau format ou l’audio.

Une commande porte les trames réellement consommées au moment de son émission. Consommation et changement demandé forment ainsi une seule opération ; n’incluez jamais les trames en attente qui vont être abandonnées. Exemples :

```json
{"type":"seek","epoch":0,"frames":4096,"position_ms":30000}
{"type":"edit_queue","epoch":0,"frames":4096,"revision":1,"items":[{"occurrence":2},{"track":"track:…"}]}
{"type":"stop","epoch":0,"frames":4096}
```

Après `queue` ou `reset_ack`, `stop` avec `frames: 0` peut annuler la préparation pendant l’attente de `format` pour la génération courante.

Le déplacement choisit une position absolue positive ou nulle en millisecondes dans l’occurrence actuellement consommée, au plus 24 heures. Une demande au-delà de la fin réellement décodée est refusée avec `invalid_seek` ; la fin exacte fait avancer naturellement vers l’occurrence suivante. Le décodage progressif reste soumis au délai de production : un début très long peut donc produire un refus explicite plutôt que monopoliser un travailleur. Il décode progressivement le début de la source puis relance le traitement à la position demandée ; ce n’est pas une plage d’octets. Une visite affectée par un déplacement reste une écoute incomplète même si le décodage atteint ensuite la fin. La durée écoutée cumule l’audio confirmé sur ses segments, sans compter le début sauté.

Au raccord PCM, un déplacement absolu cible encore l’occurrence précédente tant que le client n’a confirmé aucune trame du morceau suivant. Si le déplacement est abandonné avant la consommation du nouveau PCM, le point de reprise conserve la dernière position confirmée et les écoutes déjà terminées restent complètes.

`edit_queue.items` remplace uniquement la suite future : les occurrences passées et l’occurrence actuelle sont conservées. Réutilisez une `occurrence` future pour la déplacer ; omettez-la pour la supprimer. Un `track` crée une nouvelle occurrence depuis une référence actuelle du catalogue. Un identifiant existant doit appartenir à la suite future et ne peut apparaître deux fois dans son remplacement. Les nouvelles références de piste peuvent se répéter volontairement. La file résultante complète est limitée à 64 occurrences. `revision` protège contre une édition fondée sur une ancienne version de la file. Pour passer l’occurrence actuelle, déplacez-vous jusqu’à sa fin ; sa suppression par édition de la suite est refusée.

Avant d’enregistrer une modification, le serveur vérifie les sources des occurrences futures conservées et ajoutées. Une occurrence conservée doit toujours correspondre à la source enregistrée. Vous pouvez retirer une occurrence future dont la source a changé ou disparu.

Les pistes ajoutées doivent encore correspondre aux fichiers catalogués. Si un fichier a disparu ou changé, le serveur refuse l’édition avant toute modification de la file ou de sa révision. La position déjà consommée peut toujours être enregistrée.

Un déplacement ou une édition réussis abandonnent le PCM préchargé, augmentent `epoch` et renvoient une frontière de remise à zéro :

```json
{"type":"reset","epoch":1,"revision":2,"items":[{"occurrence":1,"track":"track:…"},{"occurrence":2,"track":"track:…"}],"current_occurrence":1,"position_ms":30000}
```

Le client doit cesser d’utiliser les trames de l’ancienne génération, vider les buffers non consommés de l’application et du périphérique, remettre son compteur cumulatif à zéro et confirmer la frontière :

```json
{"type":"reset_ack","epoch":1}
```

Le serveur envoie ensuite seulement le nouveau format, la position de piste et le PCM. Le décalage source renvoyé fait partie de la nouvelle horloge : les trames de génération commencent à zéro, mais la piste peut commencer au milieu. Les confirmations et commandes d’une ancienne génération sont refusées. Chaque déplacement ou édition réussis augmente génération et révision. Envoyez `reset_ack` dans les dix secondes ; aucun nouveau PCM ne précède cette confirmation, et authentification/révocation/arrêt serveur restent vérifiés pendant l’attente. Modifier la suite peut donc interrompre brièvement l’audio actuel pour remplacer le préchargement. Seules les transitions naturelles compatibles inchangées conservent le traitement continu ; une commande utilisateur n’est pas annoncée comme gapless. `stop` demande la sauvegarde de l’écoute confirmée et du point de reprise, puis termine le socket.

Si la clôture du quota de lecture supervisée échoue, le serveur termine le socket avec une erreur. Les trames déjà confirmées restent prises en compte lors de la validation de l’historique et du point de reprise.

### Reprise explicite et durabilité du point de reprise

Reconnectez-vous avec une session de compte valide, puis envoyez ceci comme premier message :

```json
{"type":"resume","profile":"desktop"}
```

La reprise restaure la file sauvegardée, l’occurrence actuelle, la position source confirmée et les réglages de lecture. Le point de reprise conserve la fréquence de sortie positive choisie, plafonnée à 384 kHz, y compris une fréquence source inférieure à 8 kHz ; une fréquence demandée explicitement au démarrage reste limitée à 8–384 kHz. Elle n’accepte ni nouvelle piste ni remplacement de réglages. Le serveur vérifie les sources sauvegardées contre le catalogue actuel, leur taille et leur date précise ; une source absente ou modifiée demande un nouveau scan et un nouveau démarrage, sans substitution silencieuse par un fichier de même nom. Un redémarrage du serveur invalide les sessions Bearer : reconnectez le compte avant la reprise. Aucun son ne démarre automatiquement au redémarrage du serveur. Une file entièrement consommée est sauvegardée avec `current_occurrence: null` et `position_ms: 0` ; sa reprise annonce la file, confirme son état terminé et ferme sans rejouer la première piste.

Un point de reprise confirmé peut dépasser la limite de 24 heures des déplacements manuels `seek`. Le décodeur vérifie la position sauvegardée dans la source.

Les checkpoints CUE conservent aussi l’intervalle exact sélectionné dans `cue_frames: [start, end]`, en trames PCM source, début inclus et fin exclue. La reprise et la préparation des époques suivantes exigent les mêmes bornes, en plus des preuves du fichier physique. Le serveur vérifie la feuille sur disque avant d’accepter la reprise. Un déplacement de `INDEX 01` entraîne une erreur `source_changed` avant l’annonce ou l’enregistrement de la file, avant comme après un nouveau scan. Après avoir déplacé le décodeur, le serveur revérifie la feuille avant d’envoyer le nouveau format ou l’audio. Changer seulement un titre CUE en gardant le même programme reste admis. Un ancien checkpoint CUE sans preuve d’intervalle reste lisible mais ne peut pas autoriser la reprise ; file, curseur et historique sauvegardés sont conservés. Après un nouveau scan, un démarrage explicite enregistre les nouvelles bornes du programme. Les fichiers ordinaires gardent leurs contrôles de source existants.

Une connexion reprise commence une nouvelle écoute. L’audio confirmé sur le socket précédent n’est pas recompté. Une occurrence reprise après son début reste incomplète puisque son début a été entendu dans une autre connexion ; une occurrence sauvegardée à la position zéro peut être complète si cette nouvelle connexion confirme tout son audio. Les occurrences suivantes sans déplacement peuvent se terminer normalement. Le point de reprise conserve position et réglages ; il ne prouve pas une écoute et ne crée pas un événement `Play` supplémentaire. Les positions sont arrondies à la milliseconde inférieure ; la réouverture après une édition ou une reprise peut rejouer moins d’une milliseconde d’audio source. Après un déplacement, le point de reprise conserve la dernière position d’écoute confirmée jusqu’à la confirmation de trames PCM dans la nouvelle génération ou jusqu’à la fin normale de la file. Une modification acceptée de la suite de la file est sauvegardée même si la lecture s’arrête avant la confirmation du déplacement.

Les confirmations croissantes programment une sauvegarde au plus toutes les cinq secondes. Le travailleur d’écriture borné tient le disque à l’écart de la production PCM ; les commandes réussies et une fin/déconnexion normale demandent une sauvegarde finale. Un verrou de données occupé peut retarder la publication. Un arrêt brutal du processus peut perdre les cinq dernières secondes plus le retard d’écriture, ainsi que les écoutes conservées en mémoire ; aucune consommation n’est inventée pour combler ce manque. Un point de reprise sauvegardé ne rend pas chaque confirmation acceptée durable. Ces points sont stockés dans les données personnelles privées de `user.json` et inclus dans les sauvegardes privées ; une réinitialisation du catalogue les conserve. La suppression du compte rend leur propriétaire indisponible. Commandes et sauvegardes finales attendent au plus dix secondes ; une acquisition individuelle du verrou occupé est réessayée pendant au plus cinq secondes. Un échec de publication est explicite.

En fin normale, les confirmations d’écoute interactives utilisent `occurrence` stable avec `track`, `ms_played` et `completed`. Après ces confirmations, attendez le résultat de sauvegarde avant d’annoncer le dernier point de reprise sauvegardé :

```json
{"type":"saved","profile":"desktop","revision":2,"completed":false}
```

`completed` indique que la fin du reste de la file a été atteinte et confirmée ; chaque message `recorded` précise séparément si sa visite était complète. Pour une file interactive temporaire, `profile` vaut `null` : cela n’annonce aucun point de reprise durable. Perdre cette confirmation finale laisse l’écriture incertaine et ne doit pas provoquer une double soumission d’historique.

Le serveur conserve au plus 16 profils par propriétaire et 512 au total, sans éviction automatique d’un autre profil. Dans le JSON personnel portable, `playback_states` peut être omis en l’absence de profils. Quand il est présent, il doit être un tableau. Un tableau mal formé rend le document illisible. Chaque connexion interactive accepte au plus 128 commandes et conserve au plus 256 visites écoutées. Ces limites bornent mémoire, relances du décodeur et persistance. Le client doit expliquer un refus, sans répéter indéfiniment les commandes. Répétition et aléatoire restent des choix du client sur une file bornée ; cette extension n’ajoute aucune commande serveur pour ces modes.

## Paroles et horloge du client

Récupérer les paroles locales séparément avec `GET /api/v1/lyrics?track=<référence stable>` et l’authentification du catalogue par session. L’[API de paroles](../api.md#paroles-locales) fournit le texte complet, sa catégorie d’origine et les horodatages éventuels en millisecondes. Elle n’insère aucune parole dans le PCM, ne change pas le contrôle du flux audio et ne crée aucun historique d’écoute. Cette route native n’ajoute pas de méthode de paroles Subsonic/OpenSubsonic.

Récupérer les données une fois par piste actuelle, puis suivre la position de l’audio effectivement consommé par la sortie du client. Recevoir de l’audio, un marqueur `track` ou une réponse de paroles ne signifie pas que le périphérique a atteint cette position. Dans une file PCM finie, rattacher le compteur cumulatif de frames consommées à la bonne occurrence grâce à `start_frame`/`end_frame`, soustraire son début et convertir avec la fréquence transmise. Si le client rééchantillonne, ramener d’abord la consommation du périphérique aux frames transmises. Une piste répétée recommence sa position de paroles ; l’occurrence suivante peut réutiliser les mêmes données source.

Regrouper les horodatages égaux dans l’ordre source, puis trier les groupes chronologiquement. Choisir le dernier groupe dont `at_ms` ne dépasse pas la position de la piste ; ne rien afficher avant le premier groupe horodaté. Un groupe horodaté vide efface les mots précédents ; le dernier reste actif jusqu’à la fin, sauf si un repère vide l’efface. Le décalage LRC est déjà appliqué : ne pas le réappliquer. La pause fige l’horloge. Un client pouvant se déplacer avec un autre transport audio recalcule le groupe actif après chaque déplacement au lieu de rejouer les lignes intermédiaires. En PCM interactif, ajoutez le décalage source renvoyé à la position consommée dans la piste de la nouvelle génération, puis recalculez après chaque remise à zéro ; l’ancien PCM abandonné ne fait jamais avancer les paroles.

Des paroles mêlant lignes horodatées et lignes simples conservent tout le texte source : seules les lignes horodatées commandent la surbrillance, tandis que le texte complet reste lisible. `lyrics: null` signifie aucune parole locale non vide ; une source indisponible, obsolète ou excessive produit une erreur explicite. Pour les membres d’image, l’indication de disponibilité dépend exclusivement des paroles non vides en tags du membre ; l’autodécouverte d’une LRC voisine reste réservée aux sources ordinaires. Ces règles facultatives figurent aussi dans [Compatible Aède](compatible-aede.md#paroles-synchronisées-facultatives).

## Historique d’écoute

La demande d’une seule piste enregistre au plus un `Play` ; une file enregistre au plus un événement par occurrence écoutée dans cette connexion, avec la règle personnelle existante et le propriétaire authentifié. Les remises à zéro interactives cumulent les trames confirmées avant un seul arrondi de la durée de visite, y compris pour les segments de moins d’une milliseconde ; un déplacement rend sa visite incomplète. Une connexion reprise commence une visite distincte sans rejouer l’historique de la connexion précédente ; une position source reprise non nulle garde cette visite incomplète. `ms_played` correspond aux trames confirmées dans les frontières de cette occurrence, divisées par leur fréquence et arrondies à la milliseconde inférieure. Moins d’une milliseconde n’enregistre rien. `completed` exige une fin de décodage valide pour l’occurrence et la confirmation de toutes ses trames. L’envoi seul ne compte jamais une écoute complète. Une fermeture pendant la seconde piste peut ainsi conserver une première écoute complète et une seconde partielle, sans compter les morceaux suivants.

Le champ interactif sauvegardé `Play.position_ms` indique la position source à la fin du dernier segment confirmé, y compris après un déplacement en arrière ; il est distinct de la durée cumulée `ms_played`. Un déplacement sans nouvel audio consommé ne remplace pas cette position. La couverture source de moins d’une milliseconde contribue toujours à « À écouter plus tard », sans confirmation `recorded`, événement d’écoute ni compteur.

Pour calculer le point de reprise et la portion écoutée, le serveur combine la trame source exacte du déplacement et les trames confirmées à la fréquence de sortie avant d’arrondir. Les messages `format` et `track` continuent d’indiquer leur décalage initial en millisecondes entières.

Les événements de la file restent en mémoire bornée puis sont sauvegardés ensemble à la fin ou à la déconnexion, hors décodage et production réseau. Ils ne sont pas sauvegardés durablement à chaque transition : un arrêt brutal du processus avant publication peut perdre ces écoutes en attente. Chaque source est revérifiée séparément sous le verrou partagé des données ; une occurrence invalidée ne peut pas être sauvegardée, tandis que les précédentes encore valides peuvent l’être, avec une erreur d’historique signalée. Révocation ou perte des permissions empêchent la publication tardive. Une confirmation finale perdue ne permet pas de savoir quelles écritures ont échoué.

Fermeture anticipée normale, délai dépassé ou échec de traitement peuvent enregistrer l’audio partiel confirmé comme une écoute incomplète, si source et session permettent encore l’écriture. Révocation ou identité de source modifiée/indisponible empêchent une écriture tardive. Les confirmations déclarent la consommation du client, sans prouver qu’une personne a entendu le son. Ne soumettez pas aussi cette écoute à la route explicite d’historique : elle enregistre des événements indépendants et ne déduplique pas un rapport client séparé. Perdre la confirmation finale ne prouve pas l’échec de l’écriture ; ne répétez pas aveuglément une soumission d’historique.

Avec un catalogue SQLite, la publication lit la version actuelle sur disque à partir des références indexées, sous le verrou d’écriture du dossier de données. Elle valide les sources acquittées et charge les preuves personnelles nécessaires à « À écouter plus tard » et aux trophées, dont les pistes complètes des éditions en attente et les éditions des discographies concernées. Elle conserve les preuves nécessaires pour retrouver les fichiers audio ordinaires déplacés et réassocie les anciennes écoutes si le nouveau chemin est établi sans ambiguïté, y compris après la restauration des seules données personnelles. Le scan du catalogue assure la réassociation globale. Les catalogues JSON gardent leur fonctionnement et les messages de confirmation sont les mêmes.

## Capacités et erreurs

Avant le passage en WebSocket, un refus de capacité HTTP 429 ou 503 porte le même code dans l’en-tête `Aede-Error-Code` et dans le corps JSON. Le client peut ainsi reconnaître le refus avant de recevoir le corps. Les réponses pour les identifiants invalides et les refus d’autorisation gardent leur format.

Quatre places bornent décodages actifs et travail d’historique associé. Les passages supplémentaires en WebSocket attendent en ordre FIFO jusqu’à deux secondes la libération d’une place par une connexion précédente, puis renvoient `503 playback_busy` si la capacité reste épuisée. L’annulation retire la demande ; l’arrêt du serveur est prioritaire sur une place disponible. Les comptes sur disque et la session sont revérifiés après l’attente pour empêcher une session révoquée de passer en WebSocket. Session invalide : `401 unauthorized`, auditeur : `403 forbidden`. Les commandes entrantes et chaque trame WebSocket sont limitées à 4 Kio, y compris les messages fragmentés après réassemblage ; les files finies contiennent au plus 64 occurrences. Les blocs PCM et documents de profil sortants conservent leurs bornes propres et peuvent dépasser cette limite d’entrée. Le producteur possède quatre événements en attente et la fenêtre client vaut une seconde. Démarrage/préparation de source, absence de progrès de consommation et production de source bloquée ont un délai de dix secondes ; chaque envoi possède cinq secondes. Un client en pause doit reprendre avant le délai de consommation ou se reconnecter. La confirmation de publication de l’historique attend un temps borné ; un verrou de données occupé est réessayé pendant au plus cinq secondes avant échec.

Après l’envoi de l’erreur et de la trame `Close`, le serveur attend au plus une seconde la réponse de fermeture du client ; l’arrêt du serveur interrompt immédiatement cette attente. Ce nettoyage s’arrête après 64 messages ou lorsque les données reçues dépassent 16 Kio ; chaque message reste limité à 4 Kio. Ces messages déjà en vol n’ajoutent aucun ACK à l’historique et ne démarrent pas davantage d’audio. Le compteur de consommation retenu reste figé. Les échecs d’envoi, délais de fermeture et erreurs de transport ou de limite d’entrée sont signalés par des diagnostics fixes, sans jeton, chemin de fichier ni contenu client. La réception de l’erreur finale ne peut pas être garantie si le client est bloqué ou déconnecté.

Après passage en WebSocket, un échec envoie `{"type":"error","code":"…","message":"…"}` si la connexion permet encore d’écrire, puis ferme. Examinez `code` ; le texte humain peut changer :

| Code | Sens |
| --- | --- |
| `invalid_start`, `invalid_ack` | Commande, réglage, type de référence ou compteur invalides. |
| `invalid_control` | Message interactif, génération, révision, occurrence ou limite de connexion invalide. |
| `invalid_seek` | Position au-delà de la fin décodée ou de la limite de 24 heures. |
| `state_failed` | Point de reprise absent, invalide, indisponible, limite de profils atteinte ou échec de sauvegarde/reprise. |
| `state_conflict` | Un autre socket possède ce compte/profil ou l’état sauvegardé a changé en parallèle. |
| `album_profile_busy` | La préparation DSP de l’album n’a pas obtenu une place ou le verrou des données dans son délai borné ; réessayer brièvement plus tard. |
| `album_profile_unavailable` | Les corrections DSP d’album sont illisibles ; conserver les données privées et vérifier les journaux/permissions. |
| `track_not_found`, `catalog_unavailable` | Actualiser catalogue/référence avant de réessayer. |
| `source_changed`, `source_unavailable` | Restaurer ou rescanner la source audio ordinaire. |
| `decode_failed` | Échec du décodage audio en cours de lecture ou pendant le parcours du début de la piste lors d’un déplacement. Une différence de MD5 du contenu FLAC décodé utilise aussi ce code. L’audio déjà confirmé peut être enregistré comme écoute partielle. |
| `processing_failed`, `stream_failed` | Échec DSP ou travailleur ; conserver le sens d’écoute partielle. |
| `ack_timeout` | Aucun progrès de consommation client à temps. |
| `authentication_expired` | Session expirée/révoquée ou compte ne permettant plus la lecture. |
| `history_failed` | Sauvegarde de l’historique non confirmée. |
| `server_shutdown` | Arrêt du serveur. |

Une panne de transport ou un client fermé ne garantit ni erreur JSON ni confirmation finale. Les restrictions communes des [comptes](accounts.md) et de [HTTPS](remote.md) concernent négociation et flux actif. Les contrôles automatisés PCM/transport ne valident ni gapless physique, qualité du périphérique client ni capacité du NAS cible.

## Forme d'onde du morceau complet

`GET /api/v1/waveform?ref=track:...`, authentifié, renvoie `{reference,duration_ms,sample_rate,bucket_frames,peaks}`. Le fichier actuel est entièrement décodé localement, sans DSP ni normalisation. Chaque valeur représente le maximum absolu des canaux dans une fenêtre, borné entre 0 et 1. Au maximum 2048 fenêtres sont conservées, par regroupement adaptatif ; la dernière fenêtre partielle reste présente. La durée vient des frames décodées, et non du temps écouté. Le budget est de 60 secondes de décodage et 24 heures de frames source ; les échecs restent explicites.

Si la durée de la source sélectionnée est connue, le serveur peut interrompre le calcul après trois secondes si même le double de la vitesse mesurée ne suffirait pas à tenir le budget. Une nouvelle demande pour la même révision vérifiée reçoit `409 waveform_unavailable` pendant au plus une minute, sauf si le cache contient déjà une forme d’onde valide.

Le cache dérivé reste dans `waveforms/` du dossier de données. Sa clé dépend de la piste, du chemin, de la taille, de la date précise de modification et des informations de révision du fichier. Sous Unix, celles-ci incluent le périphérique, l’inode et la date de changement des métadonnées. Sous Windows, elles incluent la date de création et la date de changement des métadonnées fournies par le fichier ouvert. Si cette dernière est indisponible, le serveur recalcule la forme d’onde sans lire ni écrire le cache. Les autres plateformes utilisent la date de création lorsqu’elle est disponible. Les lectures sont bornées. Le fichier est validé avant et après le travail, et le compte est revérifié avant la réponse. La durée, le taux d’échantillonnage, la largeur et le nombre des fenêtres du cache doivent correspondre à une source non vide possible dans la limite de 24 heures de frames, en tenant compte de l’arrondi en millisecondes et de la dernière fenêtre partielle. Le cache accepte toute fréquence source positive admise par le décodeur. Une source non vide de moins d’une milliseconde peut donc avoir `duration_ms: 0`. Une entrée incohérente entraîne un nouveau décodage et le fichier de cache d’origine est conservé. Si le dossier de cache est un lien symbolique ou si la création ou l’écriture du cache échoue, l’API renvoie la forme d’onde vérifiée et consigne l’erreur de stockage. Le plafond de 1 est appliqué aux données d’affichage avant leur conversion en float32. Les crêtes float64 finies qui dépassent ce plafond s’affichent à pleine hauteur. La capacité `track_waveform` annonce cette route. Le calcul partage un décodeur avec les aperçus spectraux, indépendant de la navigation et de la préparation de la lecture. Le cache contient uniquement les données d’affichage.

Pour une piste APE/CUE, le décodeur vérifie l’intervalle à l’ouverture de la piste. Le serveur vérifie l’intervalle dans la feuille CUE actuelle avant de répondre, y compris après une lecture du cache ou un échec du décodage. Un changement de titre permet de réutiliser le cache. Si la feuille est absente ou que l’intervalle a changé, l’API demande un nouveau scan dès la première requête.

Les erreurs d’historique conservent le code `history_failed` et précisent désormais dans le message une source modifiée ou indisponible, un stockage occupé, une lecture impossible, un échec d’écriture ou un délai dépassé. Ce dernier laisse la confirmation incertaine ; aucun client ne doit inventer une écoute réussie. Une source modifiée nécessite un nouveau scan. Le journal serveur conserve la cause technique. Ces diagnostics ne relâchent ni la validation d’identité du fichier ni l’acquittement des échantillons consommés.

## Mots DSD originaux pour une sortie DoP native

La capacité `dsd_original_playback` de `/api/v1/status` annonce ce transport facultatif. Elle ne prouve pas la présence d’un DAC compatible chez le client. Un ancien moteur omet cette capacité ; le client natif doit alors refuser le mode demandé, sans recevoir silencieusement du PCM converti.

La demande `start` authentifiée existante accepte `dsd_output: "dop"` avec `normalize: "off"`, sans `sample_rate` ni `profile`, avec grave/aigu à zéro. Le champ `pcm_encoding` doit être omis : il négocie du PCM et est refusé pour DoP. La valeur par défaut `pcm` conserve le contrat et les formes JSON précédentes. Le mode original refuse normalisation, tonalité, changement de fréquence et profil/reprise persistants. Il admet seulement les DSF/DFF non compressés DSD64/128 mono/stéréo vérifiés depuis leur contenu. Les en-têtes de toutes les pistes choisies sont contrôlés avant tout audio ; chaque connexion/époque conserve une seule fréquence DSD. Une file mélangeant DSD64 et DSD128 est explicitement refusée ; des visites distinctes permettent au client de réadmettre sa sortie lors d’un changement de fréquence.

Le format utilise `encoding: "dsd16le"`, les canaux originaux et `sample_rate` égal à la fréquence porteuse (176400 ou 352800 Hz). Les champs supplémentaires `source_rate`, `source_samples` et `position_samples` donnent la fréquence et les positions exactes en bits DSD par canal. Les valeurs en millisecondes sont arrondies vers le bas ; ces champs supplémentaires sont absents du PCM. Chaque trame binaire contient un mot `u16` little-endian par canal, bit DSD le plus ancien en position 15, sans marqueur DoP. Le message reste limité à 32768 octets. Ces mots ne doivent jamais être interprétés comme des flottants PCM : le client natif ajoute les marqueurs alternés dans sa sortie entière dédiée. Aède n’ouvre aucun DAC côté serveur.

Le dernier mot peut compléter jusqu’à quinze bits par du silence déclaré. `source_samples` distingue ces bits du programme original ; historique et curseur ne les comptent pas. Les compteurs ACK/fenêtre/époque utilisent les trames porteuses. Les contrôles existants d’identité de source, de session/propriétaire, de politique parentale, d’annulation, d’arrêt et de publication d’historique restent applicables. Aucun repli PCM ou décodeur externe ne remplace le mode original. Le transport ne prouve pas l’identité physique des bits au DAC ni un enchaînement matériel sans coupure.

En DSD original, seul l’échange final ACK/EOF réussi permet de déclarer une écoute complète. Le client attend la vidange native et la restauration du périphérique avant de confirmer la dernière trame. Un arrêt ou un socket fermé/en erreur conserve la durée réellement confirmée, mais marque chaque visite de ce socket incomplète, même si son compteur atteint une frontière de piste annoncée. « À écouter plus tard » conserve les portions confirmées et attend aussi la réussite de cet échange pour valider la fin de la source. Le PCM conserve ses règles de complétude par occurrence.

En mode interactif, `{"type":"seek","epoch":0,"frames":0,"position_samples":1968}` déplace exactement le curseur. Il faut choisir exactement un champ entre `position_samples` et `position_ms`. La position en bits est un multiple de seize, sauf pour la fin exacte de la source ; le PCM refuse ce champ. Un déplacement DoP en millisecondes est arrondi vers la frontière de seize bits précédente. Les messages queue/reset DoP incluent `position_samples`, confirmé par le format suivant. Les confirmations de réinitialisation et les compteurs de la nouvelle époque conservent leur sens. Pour reprendre un morceau après pause, le client doit replacer son curseur exact avant d’admettre les mots dans le périphérique ; un curseur limité aux millisecondes ne préserve pas chaque bit.

Un déplacement DoP reste lié au dernier format de source annoncé au client. Signaler son dernier mot consommé pendant ce déplacement n’active pas à lui seul l’occurrence suivante : la piste courante peut encore être rembobinée pendant la vidange native. Une fois le format suivant annoncé, le déplacement cible cette nouvelle occurrence. L’historique conserve le compte final réellement consommé.

## Marge explicite pour le DSP client

Un démarrage PCM d’une seule piste peut ajouter `"client_dsp":true`. Il conserve la fréquence décodée d’origine (sans `sample_rate`), une tonalité serveur plate, sans file finie, DoP ni profil sauvegardé. Le déplacement interactif reste possible ; l’édition de file est refusée pour cette source finie. La normalisation existante reste disponible. Ce contrat désactive l’écrêtage serveur pour permettre au client de protéger le signal après son propre mélange ; il n’active aucun effet côté serveur.

Le message de format confirme `"client_dsp":true` et peut inclure `"pcm_peak":1.1220185`, une crête linéaire finie et positive ou nulle, gain de normalisation serveur inclus. En mode album, une édition exige des mesures couvrant le programme complet. Le serveur omet cet indice lorsque les preuves manquent ou quand le filtrage, la conversion ou le mélange des canaux rend la mesure disponible inapplicable. Un client demandant ce contrat refuse une confirmation absente ou différente. Sans cette demande, le PCM garde sa protection habituelle.

Ces valeurs peuvent dépasser le plein niveau dans les limites numériques finies du client. Le client applique sa protection finale avant conversion vers le périphérique. Les contrôles d’identité de source, d’admission et d’historique fondé sur la consommation restent applicables.

## Ordre ALAC facultatif

La capacité `alac_layout_assumption` permet `assume_alac_layout: true` dans une demande PCM. Absent/false conserve le contrôle strict. True suppose les rôles Apple de 3 à 8 canaux seulement quand chan est absent ; une disposition déclarée invalide ou contradictoire reste refusée. Incompatible avec DoP. Chaque message `format` confirme explicitement `assume_alac_layout: true` ; le client demandeur doit refuser une absence de confirmation. Ce choix vaut pour la session, reste enregistré dans les points de reprise nommés et sépare les identités de sonie. Les anciens points de reprise restent stricts ; une valeur présente non booléenne est une erreur. Les métadonnées et l’analyse par défaut restent inchangées.

## Livrets PDF des albums

La capacité `album_booklets` annonce `GET /api/v1/booklets?ref=release:…` : les PDF adjacents dont le nom contient Digital Booklet, avec identifiants opaques, noms et tailles. Ajoutez `id` pour lire un PDF original. L’authentification du catalogue et sa projection parentale s’appliquent ; aucun chemin de fichier n’est exposé. Après un clic explicite, Phémios natif ouvre une copie authentifiée dans le lecteur PDF par défaut du système.

La capacité `album_videos_v1` expose `GET /api/v1/album-videos?ref=release:…` pour les vidéos MP4 et M4V du dossier de l’édition. La liste fournit les identifiants opaques, noms, tailles et durées en millisecondes lorsqu’elles sont connues. Fournissez un identifiant et un `offset` aligné sur 512 Kio pour lire un bloc. `next_offset` vaut null à la fin du fichier. Chaque lecture vérifie l’identité du fichier et la visibilité de l’édition par le compte. Les vidéos jusqu’à 128 Mio sont lisibles depuis cette interface.

Le plafond de 32 candidats par liste vidéo s’applique aux seuls formats demandés. Un livret ou une vidéo déjà identifié reste accessible si l’ajout de fichiers voisins fait dépasser ce plafond. Un fichier qui disparaît pendant le parcours est ignoré et les autres restent visibles.

Avec la capacité `album_video_ranges_v1`, la même route accepte l’identifiant de la vidéo, `encoding=binary` et un en-tête HTTP `Range` simple et inconditionnel. Une réponse 206 fournit jusqu’à 2 Mio d’octets originaux et précise la plage dans `Content-Range`. La lecture suivante peut repartir à n’importe quel offset. Une plage hors limites renvoie 416. Aède vérifie la session, le catalogue et le fichier avant chaque réponse.

Quand la liste indique `chunk_encoding: "hex"`, le client peut demander `encoding=hex` avec un identifiant et un offset aligné sur 2 Mio. Le champ `hex` contient les octets d’origine par paires de chiffres hexadécimaux. Cette option réduit le nombre de requêtes et la taille du JSON. Les anciens clients peuvent toujours lire les tableaux d’octets.

### Champs facultatifs de rendu et d’intégrité

Un lancement PCM interactif d’une seule piste accepte `pcm_window_ms` (1000–5000, 1000 par défaut). Un profil nommé garde ce réglage à la reprise. Les anciens profils sans ce champ utilisent 1000 ms. Avec une fenêtre personnalisée, la modification de la suite ne peut pas transformer la piste en file ni agrandir une file existante. Un client DSP peut aussi demander `target_lufs` (−30 à −9, −18 par défaut). Les demandes pour une file/du DoP/un flux non interactif, les valeurs nulles et les dépassements sont refusés. Une cible personnalisée exige également `client_dsp`. Le SDK partagé adapte un gain source résolu à la référence demandée avant plafonnement de crête. Un gain indisponible reste unitaire ; il n’est pas interprété comme une mesure implicite.

`format.normalization_reference_lufs` confirme la référence configurée, pas un loudness effectivement atteint ; une mesure absente peut laisser le niveau inchangé. La source possède cette décision. `format.max_unacknowledged_frames` confirme la fenêtre bornée ; les ACK restent fondés sur les trames sources consommées. Un flux PCM unique annonce `pcm_integrity: "sha256"`. La fin fournit `pcm_sha256` des octets PCM transmis dans l’encodage négocié et éventuellement `source_integrity` par périmètre ; les fins de pistes d’une file peuvent fournir leurs preuves source. Aucune empreinte SHA n’est annoncée pour les files et le DoP. La comparaison exige une fin complète à époque et nombre de trames identiques. Ces champs ne certifient ni les bits entiers originaux après conversion ni la sortie du DAC.

## Corrections DSP d’album

La capacité `album_dsp_profiles` permet de demander `album_dsp: "server"` pour appliquer la correction de l’édition appartenant au compte authentifié, ou `"client"` pour recevoir son document opaque dans `format.album_dsp`. `off`, le défaut, ne lit pas les corrections privées. Le mode client exige une piste unique interactive, sans `tracks`, `sample_rate` ni profil sauvegardé ; il refuse les éditions de file. Seule une correction active confirme `client_dsp: true`. Le document est limité à 8192 octets UTF-8 ; son message JSON échappé peut dépasser 4 Kio et demande un budget de réception adapté. Le client valide document, disposition source et confirmation avant de l’appliquer une seule fois.

La préparation attend au plus deux secondes l’admission réservée, puis au plus deux secondes un verrou court du magasin personnel. Les identifiants courants et l’arrêt sont revérifiés après l’attente du verrou. L’attente du worker admis observe aussi l’arrêt du serveur, prioritaire même si le résultat est déjà prêt. Une tâche encore en file peut être annulée ; une lecture commencée conserve son permis et son verrou jusqu’à sa fin. Les refus restent distincts : `album_profile_busy`, `enrichment_playback_busy` si le verrou expire alors qu’un enrichissement est en cours, et `album_profile_unavailable` en cas de lecture impossible. Les données privées restent conservées en cas d’échec.

Le serveur vérifie la compatibilité de la correction avant d’annoncer le format ou d’envoyer le PCM de la piste. Une égalisation gauche/droite indépendante exige une source décodée stéréo, y compris en mode client. En cas de refus, la piste précédente conserve les dernières trames produites par son rééchantillonneur. Les corrections sont figées pour l’époque préparée ; une modification ultérieure ne change pas le PCM déjà soumis. Les reprises de profils rendus côté serveur conservent ce choix et relisent les corrections du propriétaire courant. Les transports entiers et DoP refusent toute demande différente de `off`.
