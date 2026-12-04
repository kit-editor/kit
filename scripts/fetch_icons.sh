#!/bin/sh
# Fetch the JetBrains "New UI" (expui) icons Kit uses, pinned to one intellij-community commit.
# Icons: Apache License 2.0, (c) JetBrains s.r.o. — https://github.com/JetBrains/intellij-community
set -eu
cd "$(dirname "$0")/.."
SHA=0a517940ef82fbe9f773f8c9207540e486901e90
BASE="https://raw.githubusercontent.com/JetBrains/intellij-community/$SHA"
OUT=crates/kit-app/assets/icons
mkdir -p "$OUT"

get() { # get <repo dir> <name>: prefer the _dark variant, fall back to the light one
  if ! curl -fsSL "$BASE/$1/$2_dark.svg" -o "$OUT/$2.svg"; then
    curl -fsSL "$BASE/$1/$2.svg" -o "$OUT/$2.svg"
  fi
}

FT=platform/icons/src/expui/fileTypes
for n in java javaScript typeScript vue html css json yaml markdown sql toml xml properties gradle groovy \
         shell text unknown image docker graphql gitignore config archive editorConfig; do get $FT $n; done

NODES=platform/icons/src/expui/nodes
for n in folder package module sourceRoot testRoot resourcesRoot class classAbstract interface enum annotation \
         method function property field variable; do get $NODES $n; done

KT=plugins/kotlin/base/resources/resources/org/jetbrains/kotlin/idea/icons/expui
for n in kotlin kotlinScript kotlinGradleScript classKotlin abstractClassKotlin interfaceKotlin objectKotlin \
         enumKotlin annotationKotlin typeAlias functionKotlin fieldValueKotlin; do get $KT $n; done

curl -fsSL "$BASE/LICENSE.txt" -o "$OUT/LICENSE-intellij-community.txt"
echo "$SHA" > "$OUT/SOURCE"
ls "$OUT" | wc -l
