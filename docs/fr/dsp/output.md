# Sortie, indicateurs et diagnostics

Le son entendu inclut traitement Aède, sortie, système et périphérique. Les diagnostics identifient ce qu’Aède observe, sans qualifier tout le parcours de transparent ou bit-perfect.

## Sortie native et secours

`aede play` ordinaire utilise CPAL natif lorsqu’un format/canaux compatibles existent, sinon ffplay. Sans effets est le défaut local et privilégie la fréquence source ; DSP conserve la priorité au flottant. Bit-perfect strict exige un appareil matériel explicitement admissible : ALSA directe sur Linux glibc ou le moteur entier exclusif USB CoreAudio partagé sur macOS. Windows et les routes musl statiques restent refusés ; l’exécution sur périphérique et la qualification par capture numérique restent à vérifier. Les profils vérifiés Opus, AAC et ALAC se décodent nativement ; les replis hors de ces profils restent distincts. Voir [les formats](formats.md). Pour choisir explicitement une sortie ordinaire :

```sh
AEDE_AUDIO_BACKEND=native aede play /chemin/vers/morceau.flac
AEDE_AUDIO_BACKEND=ffplay aede play /chemin/vers/morceau.flac
```

`native` exige ce parcours sans secours silencieux ; ffplay doit être installé pour l’autre. Aède lui transmet des blocs traités `f32le`. La sortie native reçoit les données dans un tampon préalloué aligné par trames ; le callback Aède n’alloue, ne verrouille ni ne journalise. Pénuries et erreurs hôte restent possibles. L’historique est écrit de manière asynchrone pour ne pas bloquer le décodage.

`aede play --list-devices` affiche noms et identifiants natifs sans démarrer la lecture. Un `--output-device` explicite désactive remplacement/repli automatique ; le mode strict refuse aussi ffplay imposé. Voir [les modes de lecture](../cli/play.md#playback-policies-and-strict-output) pour l’admission et les limites des archives Linux statiques. Un appareil listé ou une admission logicielle réussie ne prouve pas l’identité numérique physique.

ALSA direct possède des tests de simulation logicielle et d’API avec configuration Linux simulée ; compilation native Linux, édition des liens, fonctionnement réel et capture numérique restent non vérifiés. Ces contrôles doivent réussir sur la plateforme visée avant de présenter sa sortie matérielle comme validée.

## Lire les étapes

Repérez mode de lecture, appareil/backend et format, fréquences/canaux source et sortie, source/gain de normalisation, marges de sonie/tonalité et conversions nécessaires. Sans effets signale adaptations et conversions entières réduisant la précision au lieu de revendiquer une sortie stricte. Strict distingue préservation source et capture physique non mesurée. Une étape désactivée diffère d’une étape indisponible. La réduction dynamique reste indisponible sans limiteur ; la CLI n’invente pas ce compteur à partir du garde.

## Mesure de crêtes en sortie

Le compteur observe les trames complètes de PCM protégé transmises à la sortie. Il donne nombre de trames, crêtes d’échantillons avant/après protection, estimation suréchantillonnée de crête vraie si disponible et nombre de valeurs modifiées par la protection. Une amplitude 1 vaut 0 dBFS ; en dessous, on reste sous pleine échelle. Une crête vraie inconnue n’est pas zéro.

À 192 kHz et au-delà, la crête vraie est inconnue faute de suréchantillonnage ; un échec de mesure peut aussi l’indisponibiliser. Des statistiques de segment incomplet sont explicitement indisponibles, pas prétendues complètes. Mesures avant dither/conversion du périphérique, sans mesure du son physique. Les [LUFS source](measurements.md) sont observés séparément avant traitement.

## Pénuries, erreurs et vidange

Compteurs de trames consommées, occupation bornée, pénuries de file et xruns hôte distinguent données décodées en retard et problèmes du pilote. Une **pénurie** signifie que la sortie demande des échantillons pas encore arrivés ; du silence exact peut être transmis. Une notification récupérable de route/ordonnancement n’est pas toujours fatale, mais reste un avertissement visible.

La sortie stricte traite les interruptions du programme, changements de route et erreurs de sortie inconnues comme des échecs définitifs de préservation, sans reprise automatique. En mode ordinaire comme en mode strict, l’historique natif compte les trames consommées par la sortie et exige une fin normale de la source pour enregistrer une écoute complète. Avec ffplay, la durée d’une écoute interrompue est estimée à partir des trames soumises et du temps actif. L’historique distant suit les confirmations du client. Vérifier la lecture physique au DAC demande une mesure distincte.

Vidange finale et changements de format gardent les commandes utilisables. La vidange native considère cinq secondes sans progression consommée comme une erreur. CPAL ordinaire ajoute une tolérance hôte d’environ 100 ms en temps actif, hors pause ; ALSA direct utilise le retard matériel déclaré et une vidange non bloquante réussie. Aucun ne prouve physiquement qu’un échantillon est sorti du DAC. Ces limites ne certifient ni latence, ni jonctions parfaites, ni performances NAS.

En cas d’échec, conservez le message, vérifiez dépendances/formats/canaux et comparez avec tonalité plate et normalisation off. Ne supprimez ni originaux ni données pour réparer une erreur de périphérique. [Continuité](continuity.md) distingue jonctions PCM testées et sortie physique non mesurée.

<div id="bit-perfect-acceptance-evidence" data-legacy-anchor></div>

## Preuves d’acceptation bit-perfect

| Contrôle | Preuve et portée actuelle |
| --- | --- |
| MD5 source FLAC et référence PCM indépendante | Une somme audio FLAC présente est comparée à la fin complète de la source. Une référence PCM indépendante fournit les valeurs attendues pour les tests FLAC/WAV ; un WAV n’a pas de somme FLAC. Aucun de ces contrôles ne valide seul la sortie en aval. |
| Tests des adaptateurs exacts, file et transport | Établissent le comportement logiciel des échantillons/trames dans le périmètre implémenté. Simulations et captures synthétiques ne valident ni Linux natif ni le matériel. |
| Compilation, édition des liens et lecture Linux natives | Doivent être exécutées sur l’hôte GNU/Linux réel et l’appareil ALSA direct. Les contrôles d’API sous configuration Linux simulée ne suffisent pas ; l’acceptation native reste à faire. |
| Comparaison d’une capture numérique complète | Demande des échantillons identiques après rangement/élargissement documenté et un seul décalage de latence fixe, avec relevé route/formats/charge. L’acceptation de captures matérielles réelles reste à faire. |

Le [protocole technique d’acceptation stricte](../../coding/bit-perfect-acceptance.md) définit référence, provenance de capture, grille d’essais et preuves conservées. Un retour logiciel valide le parcours logiciel observé ; un retour numérique matériel ne valide que sa frontière enregistrée. Ne pas utiliser corrélation analogique, ajustement de gain, rééchantillonnage, correction de dérive ou tolérance d’erreur pour transformer une différence en identité. N’accepter que les routes/réglages et formats réellement mesurés.

Les [effets Phémios natif](effects.md) disposent de mesures distinctes de gain préventif et réduction true peak. Les indicateurs CLI et le garde-fou par défaut n’acquièrent pas des mesures de limiteur simplement parce qu’ils partagent le DSP. `--ramp-ms` explicite utilise la sortie native et refuse ffplay forcé, DoP et bit-perfect strict.

## Réglages partagés du rendu

Dans un fichier FLAC natif de durée connue, la préécoute part directement du bloc contenant la position demandée et écarte les seules trames qui la précèdent dans ce bloc. Le déplacement conserve la préparation de la sortie PCM et du DSP. Le décodage progressif reste disponible pour les autres formats, à la fin déclarée ou au-delà, et si le bloc ne peut pas être atteint directement. Si le début du FLAC a été sauté, la vérification d’intégrité du fichier entier reste partielle.

Lors d’un déplacement, le flux précédent continue pendant que la nouvelle sortie démarre en pause et met en tampon le son à la position demandée. La bascule attend un premier callback du périphérique et la réserve de démarrage, ou la fin du décodage s’il reste peu de son. Si le tampon n’est pas prêt dans la durée configurée, le démarrage conserve sa mise en tampon ordinaire. Le changement de flux peut encore ajouter un délai côté pilote.

Le curseur de la préécoute part d’une trame source décodée. Si la position demandée dépasse la fin, le décodage progressif ramène le curseur à la fin réelle. Une fois confirmée, cette fin borne également le curseur quand l’arrondi de la dernière trame rééchantillonnée le ferait dépasser. La sourdine conserve le volume choisi et l’audio préparé dans le tampon. Le callback du périphérique émet du silence tandis que la lecture avance. Lever la sourdine rétablit le son au callback suivant.

Après la dernière trame audio, le callback détecte la fermeture d’une file vide même en pause. La fin de lecture attend toujours l’échéance estimée du dernier bloc confié au pilote. La sélection d’une sortie PCM écarte les configurations réservées au DSD avant de classer les formats et largeurs compatibles à la fréquence sélectionnée.

Les changements de filtres à chaud sont vérifiés sur la disposition utilisée par le DSP avant leur mise en file. Sur un flux multicanal, le crossfeed casque, l’égalisation de sortie gauche/droite indépendante et les réponses impulsionnelles de sortie stéréo sont refusés pendant que la lecture se poursuit. Le traitement stéréo conserve ses filtres stéréo sur un périphérique disposant de sorties supplémentaires.

Les profils de lecture version 1 acceptent un objet facultatif `render` : `target_lufs` (−30 à −9, −18 par défaut), `output_rate` (null/automatique ou horloge admise), `quality` (`standard`/`high`) et `buffer_ms` (100–4000, 500 par défaut). La normalisation conserve les modes désactivé/piste/album. Validation, propriété du gain, conversion et fusion JSON sont centralisées dans Aède. Les clients éditent le même document. Les anciens profils conservent leurs valeurs par défaut. `high` double le budget du filtre sinc de 256 à 512 trames lorsque la conversion est nécessaire ; son coût CPU augmente, sans démonstration d’un bénéfice audible. Une horloge indisponible provoque un refus explicite. Les routes conservant les bits originaux refusent ces réglages PCM.

Les files PCM natives attendent un cinquième de leur capacité au démarrage et à la reprise après sous-alimentation, avec un minimum de 50 ms. À 48 kHz, un tampon de 100 ms contient jusqu’à 4 800 trames, contre 24 000 pour le réglage par défaut de 500 ms. Un tampon court réduit le délai des réglages en direct et tolère moins bien les retards des workers. Phémios négocie au besoin une fenêtre ACK serveur bornée entre 1 et 5 secondes ; la valeur par défaut reste une seconde. Les ACK comptent toujours les trames sources consommées, jamais le préchargement ou les silences insérés. Les Xruns du pilote sont comptés et récupérables ; les autres erreurs terminales arrêtent la lecture. Aucun tampon ne garantit les échéances sous une charge arbitraire. DSP, décodage, HTTP, empreintes et interface restent hors du callback du périphérique.

Si le callback demande plus de trames que la réserve prévue, la sortie attend de pouvoir remplir ce callback dans la limite de la capacité de la file. Une file pleine peut alimenter un callback plus grand qu’elle. La fermeture de l’entrée libère les dernières trames même sous le seuil de réserve.
