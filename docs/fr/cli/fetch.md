# fetch — Enrichir depuis des sources

fetch déclenche explicitement le réseau. Sans option de passe, il interroge MusicBrainz sur artistes et albums. Choisir des passes exécute les familles demandées ; les paroles ne sont jamais activées implicitement. Les chemins existants limitent aux dossiers, les autres mots limitent aux noms d’artistes/albums. Les deux se combinent et restreignent chaque passe indépendamment.

La portée d’un dossier comprend les artistes crédités sur ses pistes locales et leurs artistes d’album. Un invité sans album propre reste admissible aux passes d’artistes lorsqu’une de ces pistes est dans le dossier sélectionné ; les artistes présents uniquement dans d’autres dossiers sont exclus.

Les recherches exactes MusicBrainz exigent des UUID complets. Les tags d’identifiant malformés sont conservés, mais ne peuvent former une adresse de recherche ni établir une certitude. L’identification utilise un autre identifiant exploitable s’il existe, sinon une proposition par nom à examiner ; un groupe d’album valide reste donc utilisable malgré un tag d’édition malformé. Un identifiant d’artiste mémorisé malformé ne peut lancer une discographie ni enregistrer une réponse terminée.

Les recherches par nom d’artiste, d’album ou de label traitent les variantes majuscules/minuscules d’un UUID valide comme un seul candidat. Des identités différentes de même rang restent ambiguës ; une proposition conserve son niveau de confiance de recherche.

Un nom composé uniquement de signes, comme `!!!`, reste un filtre littéral pour `fetch`. Pour MusicBrainz, la comparaison d’un titre ainsi composé conserve aussi ses signes. En cas d’ambiguïté, chaque identité figure une seule fois.

La passe ordinaire sur les albums suit un identifiant exact d’édition ou de groupe ajouté ou corrigé, sans exiger `--full`. Une redirection déjà vérifiée couvre l’identifiant interrogé et l’identifiant canonique. Une ancienne proposition par nom ou une réponse portant sur une autre identité ne suffit pas pour la nouvelle recherche.

Les actualisations ordinaires et celles des crédits d’édition conservent une adresse de pochette déjà enregistrée lorsque le groupe MusicBrainz ou l’édition exacte correspond toujours à sa portée d’origine.

Un résumé Wikipedia de type reconnu avec un extrait `null` permet à `--summaries` d’essayer la langue suivante. Une fiche marquée absente par Wikidata ne valide pas un résultat vide. Une ancienne biographie dont le texte ou l’attribution est vide reste actualisable.

Un lien Discogs exploitable conservé dans une preuve MusicBrainz fiable de label permet de récupérer son profil sans identifiant MusicBrainz, sur la page du label comme avec `fetch --discogs`. Compléter un lien absent exige un UUID MusicBrainz valide : un sélecteur local ou mémorisé malformé est refusé avant toute requête, en conservant les preuves et décisions précédentes.

Les réponses et images locales existantes sont réutilisées ; --full redemande les réponses, sans écraser les images locales. --dry-run liste les demandes sans les envoyer. Un gros traitement peut demander confirmation ; --yes l’accepte. Les réponses terminées sont sauvegardées progressivement : une reprise les réutilise. Avec le serveur Unix local, le travail survit à la déconnexion de la CLI et s’arrête via cancel.

Les identifiants MusicBrainz connus permettent des crédits précis d’enregistrement/œuvre/édition ; propositions approximatives et conflits restent des preuves séparées pour review. Les passes secondaires de discographie, résumés et images suivent seulement une identité exacte ou explicitement acceptée ; les propositions rejetées sont ignorées. Accepter une correspondance conserve son score initial. --credits et --recordings sont équivalents ; les demandes de crédits d’enregistrement correspondent aux noms d’artistes, aux titres d’albums et aux titres de pistes. --identify utilise les empreintes et les clés AcoustID ; --fanart/--logos exigent AEDE_FANARTTV_KEY. Garder les clés dans l’environnement, jamais une page publique ni URL.

`aede fetch --credits --credit-ref REF --yes` limite l’enrichissement à une piste ou une édition précise. Une piste couvre son enregistrement et son œuvre ; une édition couvre aussi ses enregistrements identifiés. Les réponses terminées déjà conservées sont réutilisées.

Les passes de crédits ordinaires et ciblées exigent des UUID MusicBrainz valides. Une valeur de tag malformée reste une donnée locale, mais ne peut pas devenir une URL de recherche d’enregistrement ou d’édition, même avec `--full` ; l’audit hors ligne `credits` la classe comme `unidentified`.

Les passes de pistes `--identify`, `--lyrics` et les crédits d’enregistrement correspondent au titre local de la piste, à son artiste principal ou au titre de son album. La sélection des crédits vérifie chaque placement local, même lorsqu’un même enregistrement porte des titres différents selon les parutions ; sa réponse terminée reste partagée par identité d’enregistrement. L’identification conserve aussi sa correspondance par chemin de fichier.

`--identify` écarte les sélections SACD, intervalles CUE et membres d’images de données : l’empreinte conservée mesure le fichier physique, pas chaque piste sélectionnée à l’intérieur. Ces pistes virtuelles sont signalées séparément, même avec `--full` ; les fichiers ordinaires restent admissibles. Les lots de paroles comparent le fichier ordinaire actuel aux métadonnées capturées du catalogue avant les requêtes fournisseur, puis avant l’écriture de l’annexe. Un fichier modifié ou absent exige un nouveau scan plutôt que de recevoir les paroles de l’ancien enregistrement.

Une réponse AcoustID terminée correspond à l’empreinte mémorisée exacte et à la durée en secondes entières envoyées au service. Si l’une change, la prochaine identification explicite peut les interroger à nouveau ; une ancienne réponse sans ce contexte est vérifiée une fois. Un échec conserve la réponse précédente et sa décision de revue. La clé de requête versionnée sert à comparer le cache, sans constituer une identité audio ni une garantie d’intégrité.

`fetch --identify --dry-run` permet de voir les fichiers à traiter sans clé AcoustID. Avant d’envoyer une empreinte conservée, Aède vérifie que le fichier correspond au catalogue, puis le vérifie à nouveau avant d’enregistrer la réponse. Si le fichier change ou devient indisponible, la CLI le signale et conserve la réponse précédente et sa décision de revue. Une réponse AcoustID illisible laisse le fichier éligible à une nouvelle tentative. Le lot continue, conserve les autres réponses exploitables et signale l’échec à la fin. Un refus explicite d’AcoustID arrête le lot. Pour plusieurs propositions portant le même UUID d’enregistrement et le même score, Aède conserve celle dont les champs de titre, d’artiste et d’album sont les plus complets. À complétude égale, le choix reste stable quel que soit l’ordre des réponses.

Le lot renvoie un code d’échec en cas de réponse invalide, y compris si le corps est illisible en JSON ou dépasse la limite de téléchargement. Une réponse HTTP 401 ou 403 d’AcoustID arrête immédiatement le lot et invite à vérifier la clé configurée.

Un index Cover Art Archive dont les indicateurs `front`/`approved` ou le tableau `types` fournis sont malformés est également un échec. Il conserve l’adresse de pochette déjà enregistrée et permet une nouvelle tentative au lieu de mémoriser une absence de couverture.

Les fichiers cdART Fanart gardent les numéros de disque du service, même avec des trous : les disques 2 et 4 utilisent `media-02` et `media-04`. Un numéro fourni illisible provoque un échec avant transfert d’image ou mémorisation de fin de traitement. Les images numérotées présentes gardent leur identité lorsqu’un autre disque devient disponible.

La récupération des paroles interroge d’abord LRCLIB avec la signature disponible. Si la réponse contient du texte simple, uniquement des repères qui effacent la ligne précédente ou aucun résultat, Aède recherche des versions synchronisées compatibles dans LRCLIB, puis essaie le cache anonyme Better Lyrics / Kugou. Les alternatives doivent conserver l’interprète et les qualificatifs du titre et respecter la durée connue à deux secondes près. Si elles ne donnent aucun résultat exploitable, Aède conserve le texte simple ou les repères valides de la réponse initiale. Les paroles existantes ne sont jamais remplacées. Une durée manquante est recherchée dans le fichier actuel, puis dans les placements/enregistrements MusicBrainz connus si possible. Voir la [récupération des paroles](../../design/lyrics.md#explicit-retrieval-with-synchronized-words-preferred).

Des paroles synchronisées valides peuvent provenir de chacun des deux champs texte de LRCLIB. Si l’ajout de l’attribution fait dépasser la taille maximale du LRC à une réponse Better Lyrics, le résultat LRCLIB disponible reste utilisable. Avant d’interroger le fournisseur pour chaque piste en attente, Aède vérifie si un LRC est apparu depuis le début du lot.

Pour un seul fichier audio existant précis, `--lyrics-choice 0` recherche les versions compatibles. Une version unique avec durée connue peut être enregistrée immédiatement ; plusieurs versions, ou toute correspondance sans durée connue, exigent un choix. La ligne JSON `AEDE_LYRICS_RESULT` indique `choose`, `written`, `instrumental` ou `missing`, avec les identifiants des candidats si nécessaire. Relancer avec `--lyrics-choice ID` sélectionne une version LRCLIB proposée ; signature, synchronisation et fichier actuel sont revérifiés avant publication. Un choix explicite sans piste locale admissible est refusé avant tout accès au fournisseur. Des paroles intégrées ou un emplacement de fichier de paroles déjà occupé produisent une erreur locale plutôt qu’un résultat `missing` ; les lots ordinaires continuent d’ignorer ces pistes. `--lyrics-track REF` lie aussi cette opération à une piste cataloguée précise et exige `--lyrics-choice` ainsi que le chemin de son fichier. Ces sélecteurs exigent `--lyrics` seul, sans autre passe ni sélection par nom/dossier.

Une récupération limitée aux paroles lit le catalogue indépendamment des sources conservées et des analyses audio. Des fichiers audio du même dossier qui portent le même nom avec des extensions différentes partagent un fichier LRC. Cela inclut les variantes de casse lorsque le volume traite ces noms comme équivalents. Les lots les ignorent et une demande précise les refuse avant tout accès au fournisseur. Une durée LRCLIB négative ou plusieurs résultats contradictoires pour le même identifiant de version constituent une réponse illisible.

La recherche automatique et le sélecteur privilégient l’album correspondant, puis la durée la plus proche mesurée en millisecondes. Le sélecteur compare les versions dans l’ordre chronologique des repères. L’ordre des lignes simultanées et les repères qui effacent le texte restent significatifs. Une entrée de recherche illisible empêche de proposer un choix. Une récupération par lot peut conserver les paroles exploitables obtenues à une autre étape. Si la réponse directe contient uniquement des repères d’effacement et fournit aussi du texte lisible, ce texte reste disponible en repli.

Un fichier adjacent `.LRC` ou dont l’extension mêle majuscules et minuscules est détecté avant même un nouveau scan. Le fichier audio doit rester identique pendant la recherche pour que le résultat soit présenté. Avec une durée connue, des paroles synchronisées valides issues de la recherche exacte LRCLIB peuvent être enregistrées même si la réponse ne fournit aucun identifiant de version à sélectionner.

Un identifiant de label fourni par des parutions permet une recherche exacte par `--labels` seulement si leurs crédits de label fiables concordent. Des identifiants différents pour le même nom imposent une recherche par nom dont le résultat reste à valider ; les identifiants répétés et variantes de casse d’un UUID restent non ambigus. Un identifiant de label local explicite garde la priorité. Le repli Discogs exige une identification MusicBrainz de label fiable, y compris sur la page de label en ligne ; seule une biographie Wikipedia fiable empêche ce repli. La réutilisation d’une URL de pochette en cache exige aussi une source d’image fiable. Une réponse Wikidata ou Wikipedia malformée compte comme un échec, en conservant biographie et attribution au lieu de mémoriser une absence ; une table de sitelinks vide ou un résumé vide valides restent des réponses terminées.

Pour `fetch --labels`, les noms composés uniquement de symboles sont comparés selon leur graphie littérale. Si le pressage actuel a un UUID d’édition valide, un crédit conservé doit correspondre à ce pressage ou à un alias d’édition vérifié. Un UUID de label différent fourni par un tag ou un crédit de pressage fiable relance une recherche en cache sans `--full`. Sans tag valide ni crédit d’édition exploitable, `--labels --full` actualise un label déjà fiable par son UUID mémorisé et conserve le score de rapprochement et la décision d’origine.

Un crédit d’édition peut fournir l’identifiant d’un label seulement si l’édition correspond au catalogue actuel. La fiche de source actuelle prime sur celles des anciens dossiers de disque. En l’absence de fiche actuelle, une seule ancienne référence sans ambiguïté reste utilisable.

Une passe ordinaire `--discogs` ignore un profil refusé même si son cache est expiré ou absent. `--full` peut refaire la requête en conservant le refus.

Après acceptation d’une correspondance MusicBrainz, la recherche Discogs indépendante est identifiée par son numéro et son nom confirmés ; le score et la décision MusicBrainz restent inchangés. Un refus Discogs existant reste prioritaire. Rafraîchir les anciens profils Discogs approximatifs avec `--full` ou la page de label en ligne ; aucune migration ne s’exécute pendant la navigation.

Les noms liés Discogs sont réutilisés seulement s’ils restent frais, pour le même profil et un texte source inchangé. Vérifier seulement le profil conserve leur date d’origine ; des visites répétées ne peuvent les rajeunir indéfiniment. Les noms expirés sont redemandés ; un échec conserve le profil et les décisions précédents.

Les tables de relations d’enregistrement ou d’édition, leurs cibles de crédit ou d’œuvre utilisées, les métadonnées d’enregistrement AcoustID et les tables d’images Wikidata/Fanart illisibles sont des échecs, pas des réponses vides terminées. Les preuves et décisions précédentes sont conservées et une nouvelle tentative reste possible. Les métadonnées facultatives absentes et les tables vides valides gardent leur sens actuel. Un portrait JPEG ou PNG déjà présent est conservé lors des passes de portraits ordinaires comme avec `--full`, avant toute requête au fournisseur. Un logo de label JPEG/PNG déjà présent évite aussi un nouveau transfert d’image ; sa recherche de métadonnées Fanart.tv peut encore avoir lieu, y compris avec `--full`.

Supprimer un portrait téléchargé rend sa réponse positive Wikidata/Fanart à nouveau récupérable sans `--full`. Une image régulière déjà présente dans le dossier d’artiste ou le cache d’un identifiant canonique/alias fusionné de confiance évite une nouvelle requête. Les absences terminées des autres fournisseurs restent en cache ; un refus explicite empêche la récupération ordinaire de la même entrée. Un échec conserve les preuves et décisions précédentes.

Le même contrôle des tables de relations s’applique aux recherches exactes d’artistes et de labels MusicBrainz, ainsi qu’aux entrées de recherche d’artistes. Une valeur `relations` présente mais illisible ne peut remplacer les liens ou membres précédemment conservés lors d’une actualisation. Une table absente, une table vide valide et les objets de relation inconnus gardent leur sens actuel.

`--portraits` essaie le fichier original de Commons quand la miniature demandée est absente ou illisible. Les mêmes limites d’image s’appliquent aux deux fichiers. Un portrait local ajouté pendant le transfert est conservé sans attribution au fournisseur.

Des déclarations actives de portrait/logo Wikidata illisibles restent des échecs, sans absence en cache ni transfert d’image. Les recherches exactes MusicBrainz d’images et de durée pour les paroles acceptent les UUID canoniques fusionnés valides ; la durée d’édition exige toujours la piste et l’enregistrement sélectionnés.

Images et paroles .lrc sont annexes, sans réécriture de tags. Les nouvelles annexes sont publiées sans remplacer les fichiers ; le système doit accepter les liens physiques, sinon la publication est refusée (par exemple FAT/exFAT). Les images d’artiste vont dans un dossier commun si disponible, sinon dans assets des données. Les images d’album restent à côté/dans artwork/. Avec fetch, --images et --size exigent --covers. --banners exige --logos ou --fanart ; chaque exclusion --no-* exige --fanart. --logos/--banners ne se combinent pas avec leur exclusion négative correspondante. Les résumés conservent source, licence et langue. Un fetch exécuté par le serveur utilise ses chemins et son environnement, pas ceux du client.

Les identifiants du cache de repli des artistes/labels doivent être des composants de chemin ordinaires uniques. Un identifiant contenant un chemin, un lien symbolique existant ou une entrée autre qu’un dossier dans cette hiérarchie n’a pas de destination. Ce contrôle vérifie la hiérarchie observée ; il ne protège pas d’un autre processus local qui remplacerait des dossiers simultanément.

`--covers` utilise d’abord l’identifiant d’édition, puis celui du groupe de parutions déjà présent dans les tags ou une source fiable. Une pochette supprimée depuis sa récupération peut réutiliser son adresse enregistrée. Le chemin mémorisé est vérifié sur disque : sa suppression ne nécessite pas de rescan avant récupération ; une entrée existante ou une présence impossible à vérifier conserve le comportement sans remplacement. Pour une cible admissible, un `--size` explicite ou `--full` redemande l’index : la largeur d’une ancienne miniature ne prend pas le dessus sur la nouvelle demande. Un front nouvellement confirmé remplace une ancienne réponse négative même si son transfert échoue, ce qui permet une reprise ordinaire. Les pixels JPEG et PNG statiques sont entièrement décodés avant publication, et leurs conteneurs doivent se terminer correctement. Les conteneurs incomplets et les flux de pixels non décodables sont refusés, ainsi que les PNG animés. Les images sont limitées à 32 Mio, 8192 pixels par axe et 16 millions de pixels ; choisir un `--size` plus petit si un original dépasse ces limites. Aucun outil externe n’est nécessaire. JPEG n’a pas de somme de contrôle d’intégrité : ce contrôle vérifie la décodabilité, sans certifier que l’original est intact.

Une pochette présente sous un nom reconnu par le scanner est réutilisée, même avant un rescan ou si elle apparaît pendant le transfert. L’image locale compte pour zéro téléchargement et zéro échec. L’index peut encore être interrogé selon les règles ordinaires ou `--full`. Les images annexes sont traitées indépendamment.

Si une adresse enregistrée renvoie HTTP 404, HTTP 410, une réponse trop volumineuse ou une image illisible, Aède consulte de nouveau l’index de l’édition ou du groupe de parutions lorsqu’il le connaît encore. Aède essaie les tailles disponibles d’une face avant avant de passer à la suivante dans l’index. Les faces approuvées sont prioritaires et chaque adresse est demandée une seule fois par tentative. Dans les mêmes cas, une image annexe peut utiliser une autre taille au même emplacement. La nouvelle adresse confirmée reste disponible si son téléchargement échoue. Un index illisible laisse l’ancienne adresse intacte. Une coupure réseau pendant le téléchargement d’une nouvelle pochette déclenche une nouvelle tentative en fin de lot.

La passe `--covers --images` conserve sa fin sous `coverartarchive-artwork` seulement après la réussite de toutes les images annexes, y compris une réponse valide sans image. La seule présence d’`artwork/` ne prouve pas que la passe est terminée. Une reprise ignore chaque fichier image déjà enregistré. Après suppression d’annexes à récupérer de nouveau, utiliser `--full` ; les images existantes restent intactes. Les paroles déjà sur disque sont ignorées même avant un rescan, et la recherche exige au moins une seconde entière de durée connue.

Si un index valide révèle des images manquantes après une passe terminée, Aède rouvre la passe avant de relancer les transferts et conserve la décision de revue. Les autres images du lot restent téléchargeables si l’une échoue. La tentative suivante reprend les images manquantes. Si une image porte plusieurs catégories, Aède retient la première catégorie d’annexe reconnue.

La recherche de pochette privilégie un identifiant d’édition local valide, puis celui du groupe de parutions dans les tags ou le graphe du catalogue. Une réponse MusicBrainz fiable rattachée sans ambiguïté à un ancien dossier de disque peut aussi fournir cette identité.

Pour chaque emplacement d’image, Aède réutilise le JPEG ou le PNG déjà présent, y compris si le fichier apparaît pendant le transfert. Le type `" Front "` désigne toujours la face avant de la pochette.

La pochette avant, les images supplémentaires de l’archive et chaque famille Fanart conservent leurs décisions séparées. Une famille autorisée peut utiliser un index partagé sans publier ni terminer une famille rejetée. Les anciens refus Fanart globaux protègent encore portrait/fond/bannière d’artiste ou pochette/cdart d’album ; les logos d’artiste et de label restent indépendants. Le portrait de secours respecte les décisions Fanart correspondantes, indépendamment de Wikidata. Ces contrôles s’appliquent aussi lorsqu’un refus précède la réponse mise en cache correspondante. `--size` rafraîchit l’index seulement s’il reste une famille demandée admissible, sans passer outre un refus. `--full` permet une relance explicite sans supprimer ni accepter le refus conservé.

L’archive essaie la taille demandée, puis l’original, puis la plus grande miniature disponible parmi les tailles prises en charge. Un index contenant seulement une autre taille de miniature ne signifie pas que l’image est absente ; les adresses blanches sont ignorées. La même sélection sert aux pochettes avant, aux annexes et à la récupération de pochettes par le serveur. Les images d’album Fanart exigent un UUID de groupe de parutions utilisable : un tag local inutilisable peut se replier sur une identification de groupe fiable, tandis qu’une édition ne remplace pas un groupe.

Après suppression d’un fichier de paroles, il peut être récupéré de nouveau avant un rescan. La passe vérifie sur disque le chemin mémorisé et la destination `.lrc` habituelle ; les entrées existantes ne sont toujours jamais remplacées.

Des en-têtes de métadonnées LRC seuls ne comptent pas comme des paroles dans un tag ou une réponse du fournisseur. Un texte non synchronisé lisible reste utilisable si le champ synchronisé ne contient que ces en-têtes ; une réponse sans paroles lisibles ne crée aucun fichier annexe et reste réessayable. Les repères temporels vides gardent leur sens, et un fichier annexe existant n’est jamais remplacé.

Les réponses directes LRCLIB vérifient aussi l’interprète, le titre et la durée fournis, y compris pour un texte simple ou un résultat instrumental. Une signature différente ou partiellement illisible est un échec. Les repères synchronisés après la durée mesurée plus deux secondes sont écartés ; des versions compatibles ou un texte simple lisible peuvent encore être enregistrés. Sans résultat utilisable, aucun fichier annexe n’est créé et une nouvelle passe explicite peut réessayer.

Une réponse qui déclare une piste instrumentale tout en fournissant des paroles est refusée. Si les champs de la réponse sont inversés, le texte simple lisible reste disponible en secours.

Une discographie est conservée uniquement si la réponse est complète. Un UUID de groupe invalide, un titre d’album absent ou vide, une page malformée, des entrées répétées, des totaux incohérents ou le dépassement de la limite de dix pages laissent la réponse précédente intacte. Une réponse complète, même vide, reste en cache après redémarrage et `--full` permet de la redemander. Les anciennes listes non vides restent utilisables. Une ancienne liste vide sans preuve de fin est récupérée une fois pour distinguer une réponse d’un artiste jamais consulté. Des entrées enregistrées illisibles invalident toute la discographie pour permettre une nouvelle demande. Les autres informations d’artiste restent disponibles. Un refus enregistré sur la référence actuelle de l’artiste empêche aussi une recherche via une ancienne référence à la même identité MusicBrainz.

Lorsqu’un dossier est sélectionné, la recherche de discographies part des albums principaux de ce dossier. Un filtre de nom peut retrouver un artiste via une référence fiable conservée. La recherche utilise toujours l’identification prioritaire de cet artiste, en privilégiant sa clé actuelle dans le catalogue. Une recherche ordinaire réutilise une discographie complète conservée sous une ancienne référence de la même identité ou d’une redirection vérifiée. `--full` actualise l’identification prioritaire.

La récupération explicite des biographies peut aussi retrouver un ancien alias d’artiste par nom ou par dossier. Elle utilise l’identification MusicBrainz actuelle de l’artiste si elle existe, ou une ancienne identification compatible. Un refus Wikipedia enregistré sous la référence actuelle s’applique au même identifiant Wikidata lors d’une recherche via une ancienne référence. Si une biographie Wikipedia est en attente, refusée ou associée à une autre identité fiable, la fiche artiste affiche son statut et son attribution. Le texte d’origine reste disponible dans l’inspection des sources.

Un refus MusicBrainz enregistré sous la référence actuelle empêche de compléter les liens et de récupérer une biographie via une ancienne référence de la même identité. Une ancienne identification MusicBrainz vérifiée peut fournir le lien Wikidata et actualiser la biographie Wikipedia déjà enregistrée sous la référence actuelle. Les fiches artiste vérifient ce lien fiable avant d’afficher une biographie sans décision de revue.

Les types de parution sont vérifiés dans les recherches par nom, les recherches exactes de groupes/éditions et les discographies : des types principal ou secondaires illisibles ne deviennent pas un album studio par défaut. Une actualisation en échec conserve la réponse précédente et sa décision de revue. Le même contrôle permet de redemander une discographie en cache illisible ; les futurs noms de types restent lisibles. Les métadonnées d’enregistrement AcoustID exigent aussi des UUID MusicBrainz valides ; un échec conserve les preuves et décisions existantes, sans enregistrer une correspondance inutilisable ni une absence.

Renseignez la clé d’application dans `AEDE_ACOUSTID_KEY` et la clé personnelle affichée sur [votre compte AcoustID](https://acoustid.org/api-key) dans `AEDE_ACOUSTID_USER_KEY`. Le distributeur peut inclure une clé d’application par défaut à la compilation avec `AEDE_ACOUSTID_DEFAULT_APP_KEY`. Une valeur valide de `AEDE_ACOUSTID_KEY` au lancement est prioritaire. `aede --version --json` signale la présence de la clé intégrée dans `acoustid_default_app_key` sans renvoyer sa valeur. La clé personnelle est réutilisable dans plusieurs applications. AcoustID exige les deux clés pour les recherches à partir du 1er janvier 2027. Aède les envoie dans les en-têtes HTTPS et place l’empreinte et la durée dans le corps de la requête. [Documentation du service AcoustID](https://acoustid.org/webservice#api-keys).

## Syntaxe et arguments

```text
aede fetch [name… | folder…] [options]
```

Zéro ou plusieurs dossiers existants ou noms. Citer les noms composés. Un chemin doit exister pour être considéré comme dossier.

## Options de cette commande

| Option | Effet |
| --- | --- |
| `--yes` | Accepter la confirmation demandée par cette commande. Vérifier l’opération auparavant ; réserver aux exécutions automatisées maîtrisées. |
| `--full` | Redemander les réponses mémorisées ; ne jamais écraser images locales ou audio. |
| `--artist-ref REF` | Limiter `--summaries` seul à une référence exacte d’artiste, sans nom, dossier ni autre passe. |
| `--summaries` | Récupérer le texte introductif Wikipedia via Wikidata, avec langue, attribution et licence. |
| `--discography` | Récupérer les parutions MusicBrainz des artistes ; missing les compare au catalogue local. |
| `--covers` | Récupérer les pochettes manquantes depuis Cover Art Archive ; les images locales ne sont jamais remplacées. |
| `--identify` | Interroger AcoustID avec les empreintes mémorisées ; les calculer d’abord avec fingerprint. Utilise `AEDE_ACOUSTID_KEY` et `AEDE_ACOUSTID_USER_KEY`. |
| `--credits` | Récupérer les crédits MusicBrainz d’enregistrement, composition et édition exacte, ainsi que les relations œuvre/partie à partir des identifiants connus. |
| `--credit-ref REF` | Limiter `--credits` à une piste ou une édition précise, sans cible positionnelle ni autre passe. |
| `--recordings` | Ancienne écriture de --credits ; comportement identique. |
| `--portraits` | Récupérer un portrait d’artiste via Wikidata, puis Fanart.tv si nécessaire. Récupérer aussi les images Commons déclarées sur Wikidata pour les contributeurs et membres de groupe identifiés. Le filtre accepte le nom figurant au crédit. |
| `--logos` | Récupérer les logos d’artistes et labels identifiés via Fanart.tv ; nécessite AEDE_FANARTTV_KEY. |
| `--fanart` | Récupérer les familles Fanart.tv : logos, portrait, bannière, fond, pochette et cdART. Nécessite sa clé API. |
| `--no-logo` | Exclure les logos d’artistes de --fanart. Nécessite --fanart. |
| `--no-label-logo` | Exclure les logos de labels de --fanart. Nécessite --fanart. |
| `--no-portrait` | Exclure les portraits de --fanart. Nécessite --fanart. |
| `--no-background` | Exclure les fonds de --fanart. Nécessite --fanart. |
| `--no-banner` | Exclure les bannières de --fanart. Nécessite --fanart. |
| `--no-album-cover` | Exclure les pochettes d’albums de --fanart. Nécessite --fanart. |
| `--no-cdart` | Exclure les images des disques de --fanart. Nécessite --fanart. |
| `--banners` | Récupérer aussi une bannière d’artiste avec --logos ou la passe complète --fanart. |
| `--labels` | Identifier les labels via MusicBrainz. Les propositions fondées sur le nom restent à examiner. |
| `--discogs` | Récupérer les profils Discogs des labels sans biographie Wikipédia par identifiant lié. Associer à `--labels` pour identifier les labels avant ; les profils récents sont conservés sauf avec `--full`. |
| `--size VALUE` | Avec fetch --covers : 250, 500, 1200 (défaut) ou original. Avec spectrum : standard (défaut) ou full ; half reste un alias. |
| `--lang CODE` | Langue préférée des résumés --summaries, par exemple fr. Sans cette option, LC_ALL non vide prime sur LANG ; un LC_ALL vide laisse LANG s’appliquer. L’anglais reste le recours ; ce réglage seul ne crée pas de demande de résumé. |
| `--images` | Seulement avec --covers, télécharger aussi les images Cover Art Archive autres que la pochette dans artwork/. Refusé sans --covers. |
| `--dry-run` | Afficher le travail prévu sans télécharger ni créer de résultats. Les outils et entrées peuvent être vérifiés. |
| `--lyrics` | Avec track, afficher les paroles ; search, chercher leur texte ; fetch, télécharger les .lrc manquants via LRCLIB et le cache public Better Lyrics. |
| `--lyrics-choice ID` | Avec `--lyrics` seul sur un fichier précis : 0 recherche les versions ; un identifiant LRCLIB positif sélectionne et revérifie cette version. Une version unique de durée connue peut être enregistrée pendant la recherche. |
| `--lyrics-track REF` | Lier l’opération de paroles à cette référence de piste stable ; exige `--lyrics-choice` et le chemin du fichier correspondant. |

La [référence des options](options.md) explique `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, valeurs et règles d’export/pagination. Elles ne rendent pas CSV/JSON ou pagination disponibles partout.

## Exemples

```sh
aede fetch --dry-run "$HOME/Music/Jazz"
aede fetch --credits "$HOME/Music/Jazz"
aede fetch --summaries --lang fr "Miles Davis"
aede fetch --lyrics "$HOME/Music/Jazz"
aede fetch --covers --images "$HOME/Music/Jazz"
aede fetch --fanart --no-background --no-cdart
```

## Résultat et erreurs

Les bilans d’images comptent chaque fichier nouvellement publié même si une image ou un logo suivant échoue. Les échecs des premières familles Fanart restent signalés si le logo échoue aussi. Une reprise compte uniquement ses nouveaux fichiers ; une famille incomplète reste éligible à une nouvelle tentative.

Chaque passe nomme son périmètre et compte réponses conservées/téléchargées, refus et échecs. “Left alone” indique qu’aucune réponse univoque n’a été choisie, pas une modification de tags. Des échecs HTTP individuels sont comptés sans arrêter forcément les requêtes et passes suivantes : code 0 ne garantit pas leur réussite complète ; lire chaque bilan. Option inutilisable ou erreur de stockage arrête le traitement. HTTP 503 entraîne des attentes croissantes bornées ; un refus persistant arrête l’exécution. HTTP 429 l’arrête immédiatement sans cette séquence de reprises. Le travail terminé reste sauvegardé. --dry-run affiche les requêtes et “nothing was asked” sans créer d’annexes, de réponses ni le verrou d’écriture ; refuser la confirmation d’un grand lot ne lance rien. Rescanner les images/paroles téléchargées pour les rattacher à la navigation du catalogue. Examiner les propositions d’identité ambiguës avant de s’y fier.

## Pour continuer

[fingerprint](fingerprint.md), [credits](credits.md), [review](review.md), [missing](missing.md).

Guide détaillé existant : [sources.md](../../sources.md).

Les couvertures d’album Fanart réutilisent la détection de pochette locale du scanner avant de télécharger l’image. Une pochette existante, même nommée autrement, évite une seconde couverture dans `artwork/`. Les pochettes manquantes et les images distinctes des disques restent récupérables.

Une réponse Fanart positive pour un logo ne bloque plus sa récupération si le fichier téléchargé a disparu. Une nouvelle passe explicite Logos/Fanart reprend cet artiste et conserve les contrôles de présence des autres images. Les réponses sans image ne sont pas répétées systématiquement. Une couverture d’album déjà détectée par le scanner évite toujours un téléchargement binaire en double.
