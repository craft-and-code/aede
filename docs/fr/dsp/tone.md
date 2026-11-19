# Régler les graves et les aigus

Aède possède deux **filtres en plateau** facultatifs : ils augmentent/réduisent une large zone de basses ou hautes fréquences, contrairement à une cloche paramétrique étroite. Graves et aigus sont des réglages d’écoute, pas une correction acoustique automatique.

## Régler et remettre à zéro

```sh
aede play "Un Album" --bass 3 --treble -2
aede play "Un Album" --bass -6 --treble 0
aede play "Un Album" --bass 0 --treble 0
```

Chaque valeur est un nombre fini entre −12 et +12 dB ; défaut zéro. Un nombre négatif fonctionne séparément ou avec `--bass=-6`. Positif augmente la zone, négatif la diminue. Zéro retire le filtre concerné ; deux zéros contournent **exactement les filtres de tonalité**. Normalisation, conversion de canaux/fréquence et protection peuvent cependant rester actives.

La lecture locale démarre sans effets. Une valeur de tonalité non nulle choisit DSP si `--playback` est omis ; elle est refusée avec without-effects ou bit-perfect explicite. En DSP, choisir `--normalize=off` pour appliquer seulement la tonalité, sans normalisation automatique de sonie.

Les points centraux habituels sont **120 Hz** pour les graves et **4 kHz** pour les aigus. Un centre situe la transition, pas une coupure brutale. Aux fréquences d’échantillonnage très faibles, ils sont abaissés sous Nyquist (moitié de cette fréquence). Fréquence/pente/Q ne sont pas réglables dans cette version. Les coefficients suivent les plateaux de l’Audio EQ Cookbook via `biquad`, avec un état par canal.

## Effet des graves, des aigus et du préampli

Dans Phémios, une hausse des graves ou des aigus utilise la marge disponible dans la bande concernée. Avec suffisamment de marge, ajouter 6 dB de graves laisse les aigus à leur niveau précédent. Le préampli agit sur toutes les fréquences. Près de la pleine échelle, le limiteur true peak peut atténuer les crêtes s’il est activé, et la protection finale peut les écrêter. Voir [Marge de niveau](headroom.md).

En ligne de commande, les options de tonalité réservent la somme des hausses. Par exemple, une hausse de 6 dB dans les graves et de 3 dB dans les aigus réserve 9 dB d’atténuation préalable. L’exemple animé illustre cette réserve prudente.

## Traitement continu

L’état des filtres survit aux transitions naturelles compatibles pour ne pas les remettre à zéro à chaque piste. Une interruption ou un flux incompatible réinitialise le traitement. Remplacer les réglages efface l’état ; la CLI les choisit au démarrage, sans éditeur de paramètres en direct avec transitions progressives.

La courbe animée illustre les plateaux et leur réserve sur un exemple synthétique. Ce n’est pas une mesure calibrée de votre pièce/casque ni du filtre Rust à chaque fréquence.

L’égaliseur partagé ajoute 1 à 32 bandes paramétriques (six au départ), les modes graphiques à 10/15/31 bandes, les canaux gauche/droite indépendants, les points déplaçables et les poignées Q. Les modifications compatibles des filtres de sortie utilisent des transitions préparées dans les clients natifs. Les préréglages portables et l’import/recherche AutoEq sont implémentés ; l’association automatique d’un profil à un périphérique reste une [proposition future](premium.md). La CLI charge ces effets via un profil/préréglage partagé, distinct des commandes larges `--bass`/`--treble`. Voir les [effets natifs partagés](effects.md).

Les clients natifs peuvent utiliser la transition couplée filtres/gain de 10 ms pour les réglages en direct ; la normalisation et le routage de la source restent capturés. Les filtres EQ avancés compatibles ont leur transition préparée distincte. Le tampon de sortie ajoute un délai de réaction audible. Voir [les effets et leur application](effects.md).
