# The virtual environment with maturin in it that scripts/build-python.sh and
# scripts/test-python.sh build the Python package from. Sourced, it defines
#
#   python_venv <folder> [python]
#
# which makes the environment afresh in the folder, with the Python given, by default
# `python` on Windows and `python3` elsewhere, and sets `venv_bin` to its programs.

python_venv() {
  local folder="$1" python="${2:-}"
  if [[ -z "$python" ]]; then
    python=python3
    if [[ "${OS:-}" == Windows_NT ]]; then python=python; fi
  fi
  "$python" -m venv --clear "$folder"
  venv_bin="$folder/bin"
  if [[ -d "$folder/Scripts" ]]; then venv_bin="$folder/Scripts"; fi
  "$venv_bin/python" -m pip install --quiet --disable-pip-version-check "maturin==1.12.3"
}
