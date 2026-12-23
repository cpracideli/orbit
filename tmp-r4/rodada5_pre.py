for n in ('codex', 'gemini'):
    if WIN: (bins / (n + '.cmd')).write_text('@echo off\r\nif "%1"=="--version" (echo 1.0& exit /b)\r\necho ' + n + ' de teste\r\nset /p x=^> \r\nset /p x=^> \r\n', newline='')
    else: f = bins / n; f.write_text('#!/bin/bash\n[ "$1" = --version ] && echo 1.0 && exit\necho ' + n + ' de teste; read x; read x\n'); os.chmod(f, 0o755)
