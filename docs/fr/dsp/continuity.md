# Décodage continu et transitions d’album

Une transition peut contenir un silence voulu ou de la musique continue. **Gapless** signifie ne pas ajouter/retirer d’audio involontaire à la jonction, pas supprimer tout silence des fichiers. Les codecs peuvent introduire retard/remplissage à interpréter avant de joindre les trames jouables.

## Ce qui est implémenté

Le décodeur progressif fournit des trames PCM finies et complètes sans lire toute la sélection à l’avance. Des fichiers réels vérifient les nombres de trames jouables FLAC, WAV, MP3 LAME et Vorbis natif. Il retire retard/remplissage MP3 déclarés et limites de pré-saut/fin Opus. Les profils vérifiés Opus, AAC/ALAC et les autres formats listés se décodent nativement ; un repli facultatif reste distinct de l’admission native. Voir [les formats compatibles](formats.md). Limites corrompues/tronquées, réinitialisations de chaînes Vorbis détectées et fins non établies produisent une erreur, pas un nombre de trames inventé.

Les formats de sortie compatibles réutilisent le flux natif ou le processus ffplay. Une session commune conserve tonalité et conversion compatibles aux jonctions naturelles, arrondit les limites cumulatives et attribue les échantillons retardés au bon morceau/gain. La fin du convertisseur n’est vidée qu’au terme du groupe. Un test réel FLAC-vers-MP3 vérifie le PCM exactement concaténé, sans trames insérées.

## Quand recommencer une session

Une incompatibilité d’entrée/sortie/tonalité relance la session. Une modification du format de sortie rouvre le périphérique. Saut, Previous, Stop et source en erreur abandonnent l’état en attente pour ne pas envoyer l’ancien audio à la nouvelle sélection. Une transition naturelle compatible diffère donc d’un saut demandé.

```sh
aede play "Un Album Continu" --normalize album
```

Sélectionnez un album catalogué avec le mélange désactivé pour conserver son ordre et sa normalisation album. La CLI utilise la file avec répétition off/one/all et mélange uniforme ou intelligent. Sur terminal Unix et console native Windows, Espace pause/reprend, `n`/Droite avance, `p`/Gauche revient ou recommence après trois secondes, `[`/`]` déplace de dix secondes, `r` change la répétition, `z` change le mélange, et `q` ou Ctrl-C arrête, sans Entrée. Une entrée redirigée désactive ces touches ; la validation sur console/périphérique Windows reste à faire. Un déplacement abandonne l’audio en attente et l’état de traitement ; les répétitions naturelles compatibles conservent la session continue. Voir [play](../cli/play.md) pour les modes, l’historique et l’explication Expert du mélange intelligent.

## Rampes des commandes et réserve bornée

Début/reprise/pause/arrêt natifs explicites utilisent une rampe de gain de 5 ms par défaut. `aede play "Un Album" --ramp-ms 20` choisit 20 ms ; un entier de 0 à 100 ms est accepté et zéro désactive le lissage. Phémios capture le choix à la prochaine ouverture de sortie, y compris pour les CD locaux. Les jonctions naturelles compatibles ne réarment pas la rampe. Elle est distincte du fondu enchaîné et de l’anticipation d’un limiteur ; DoP et bit-perfect strict n’appliquent pas de rampe PCM. L’option CLI explicite exige la sortie native.

Phémios conserve un seuil de démarrage/reconstitution de 100 ms dans son tampon d’une demi-seconde ; une source plus courte déjà terminée peut sortir immédiatement. La CLI utilise aussi une file bornée d’une demi-seconde, sans annoncer ce même seuil. Préparer du PCM à l’avance dans un tampon borné est préférable à compter sur le chargement intégral d’un titre en RAM : la mémoire seule ne garantit pas l’ordonnancement audio.

## Frontières du matériel

Le tampon natif contient au plus 500 ms à la fréquence négociée, pas une réserve illimitée. Une ouverture/décodage trop lent peut l’épuiser et produire du silence de pénurie. Buffers du périphérique, ordonnanceur et réouverture peuvent influencer la jonction audible. **Le gapless physique n’a pas été mesuré sur matériel**, y compris les transitions traitées. La continuité PCM logicielle ne garantit pas celle de tout périphérique.

La vidange finale observe la consommation de trames et les commandes, avec une tolérance hôte approximative en temps actif. Ce n’est pas un accusé physique de sortie du dernier échantillon du DAC. Voir [Diagnostics](output.md) et [contrat technique des transitions/vidanges](../../design/playback.md).

L’animation illustre jonction, retrait de remplissage et réinitialisation ; elle ne lit ni ne vérifie un album réel.
