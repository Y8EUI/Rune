#!/bin/bash
# Signs a release on the owner's PC and puts it on GitHub under his name: the source as one commit, then the signed setup by a tag.
# It lies beside: code/ (this source), setup/Rune-Setup.exe (built and tried), keys/ (the secret ones, never read by anything but
# RuneKey) and RuneKey.exe. Safe to run again. `publish.sh page`: the source and the page alone, no new release.
here="$(cd "$(dirname "$0")" && pwd)"; code="$here/code"
user=LORDSL360; name=Rune; repo="${RUNE_REPO:-https://github.com/$user/$name.git}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$code/Cargo.toml" | head -1)"; tag="v$version"
say() { echo; echo "$1"; }
stop() { say "******  $1  ******"; echo "$1" > "$here/publish.txt"; read -n 1 -s -r -p ""; exit 1; }
win() { command -v cygpath > /dev/null && cygpath -w "$1" || echo "$1"; }
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
say "1/4  أشيك على الريبو... (Rune $version)"
git ls-remote "$repo" > "$work/refs" 2> "$work/err" || { cat "$work/err"; stop "ما لقيت الريبو $user/$name، أو ما في إنترنت"; }
# A tag whose release never came out (its files were refused there) is put again; one that is out stays as it is.
again=""; if [ "$1" != page ] && grep -q "refs/tags/$tag$" "$work/refs"; then
  code_="$(curl -sL -o /dev/null -w '%{http_code}' "${RUNE_OUT:-https://github.com/$user/$name/releases/download/$tag/Rune-Update.json}")"
  case "$code_" in 404) again=1;; 200) stop "الإصدار $version منشور من قبل";; *) stop "ما قدرت أتأكد من الإصدار ($code_). جرب مرة ثانية";; esac
fi
id="${RUNE_ID:-$(curl -fsS "https://api.github.com/users/$user" 2>/dev/null | sed -n 's/^ *"id": *\([0-9]*\),.*/\1/p' | head -1)}"
[ -n "$id" ] || stop "GitHub ما رد. شيك على الإنترنت وجرب مرة ثانية"
export GIT_AUTHOR_NAME="$user" GIT_COMMITTER_NAME="$user" GIT_AUTHOR_EMAIL="$id+$user@users.noreply.github.com" GIT_COMMITTER_EMAIL="$id+$user@users.noreply.github.com"
if [ "$1" != page ]; then
say "2/4  التوقيع: اكتب كلمة المرور في النافذة اللي طلعت"
export RUNE_KEYS="$(win "$here/keys")" RUNE_ASSETS="$(win "$code/assets")"
"${RUNE_KEYTOOL:-$here/RuneKey.exe}" sign "$(win "$here/setup/Rune-Setup.exe")" "$(win "$code/release/notes.json")" "$(win "$work/out")" "$version" && [ -s "$work/out/Rune-Update.json.minisig" ] || stop "ما انوقع، فما نشرت شي"
grep -q "\"version\": *\"$version\"" "$work/out/Rune-Update.json" || stop "التوقيع لإصدار ثاني، فما نشرت شي. قول لـ Claude"
fi
say "3/4  أرفع الكود... (ممكن GitHub يطلب تسجيل دخول)"
if grep -q "refs/heads/main" "$work/refs"; then
  git clone -q "$repo" "$work/r" || stop "ما قدرت أقرأ الريبو"
  cd "$work/r" && git rm -rqf --ignore-unmatch . > /dev/null
else
  [ -s "$work/refs" ] && stop "الريبو مو فاضي وما فيه main، فما غيرت شي"
  mkdir "$work/r" && cd "$work/r" && git init -q -b main && git remote add origin "$repo"
fi
git config core.autocrlf false; git config core.safecrlf false
# Every file git knows, the page's pictures too, and nothing else that may lie in the folder.
[ -z "$(git -C "$code" status --porcelain)" ] || stop "في ملفات متغيرة داخل code، قول لـ Claude"
(cd "$code" && git ls-files -z | tar -cf - --null -T -) | tar xf - || stop "ما قدرت أقرأ الكود"
# A last look: no key and nothing of this PC's goes up.
if grep -rIlE 'minisign encrypted secret key|Users\\'"${USERNAME:-GAMING}"'|gh[pousr]_[A-Za-z0-9]{30}|github_pat_' . --exclude-dir=.git --exclude=publish.sh > "$work/bad" || find . -name '*.key' -not -path './.git/*' | grep . > "$work/bad"; then cat "$work/bad"; stop "لقيت شي حساس، فما رفعت شي"; fi
git add -A && git ls-files -z '*.sh' | xargs -0 git update-index --chmod=+x
git diff --cached --quiet 2>/dev/null && git rev-parse -q --verify HEAD > /dev/null || git commit -q -m "Rune $version$([ "$1" = page ] && echo ": the page")" || stop "ما ضبط الحفظ"
git push -q origin HEAD:main || stop "ما انرفع الكود، شوف اللي فوق"
if [ "$1" = page ]; then echo "ok page" > "$here/publish.txt"; say "******  تم. الصفحة تحدثت: https://github.com/$user/$name  ******"; read -n 1 -s -r -p ""; exit 0; fi
if ! grep -q "refs/tags/captions-1$" "$work/refs"; then git tag captions-1 && git push -q origin captions-1 || stop "ما انرفعت ملفات الكابشن"; fi
say "4/4  أرفع الإصدار الموقّع..."
# The setup is in the tag's own commit: main stays small.
mkdir -p release/out && cp "$work/out/"* "$here/setup/Rune-Setup.exe" release/out/ && git add -f release/out && git commit -q -m "Rune $version, signed" && git tag -f "$tag" > /dev/null && { [ -z "$again" ] || git push -q origin ":refs/tags/$tag"; } && git push -q origin "$tag" || stop "ما انرفع الإصدار"
echo "ok $tag" > "$here/publish.txt"
say "******  تم. الإصدار يطلع بعد دقيقتين تقريباً: https://github.com/$user/$name/releases  ******"
read -n 1 -s -r -p ""
