@echo off
rem Atualiza um Orbit portatil: espera o app fechar, troca o executavel e reabre o app.
rem Embutido por update_install.rs e testado no CI por packaging/windows/test-installer.ps1.
rem   1o argumento: orbit.exe atual; 2o: executavel baixado e ja verificado
rem Os caminhos chegam como argumentos, e nao escritos aqui, para funcionar com acentos.
rem
rem O Windows deixa renomear um exe em execucao, mas nao abri-lo para escrita. Por isso o
rem laco testa a abertura para escrita (sem gravar nada) e so depois faz o move. A espera
rem usa ping porque timeout falha na hora quando nao ha console interativo.
set /a orbit_tries=0
:wait
set /a orbit_tries+=1
if %orbit_tries% gtr 60 goto failwait
2>nul (>>"%~1" (call )) || (ping -n 2 127.0.0.1 >nul & goto wait)
del /f /q "%~1.old" >nul 2>nul
move /y "%~1" "%~1.old" >nul
if errorlevel 1 goto failmove
copy /y "%~2" "%~1" >nul
if errorlevel 1 goto failcopy
set "orbit_tries="
start "" "%~1"
del /f /q "%~1.old" >nul 2>nul
del /f /q "%~2" >nul 2>nul
goto end
:failwait
echo %date% %time% timeout aguardando o Orbit fechar >> "%TEMP%\orbit-update.log"
goto fail
:failmove
echo %date% %time% erro no move do Orbit atual para .old >> "%TEMP%\orbit-update.log"
goto fail
:failcopy
move /y "%~1.old" "%~1" >nul
echo %date% %time% erro ao copiar a versao nova >> "%TEMP%\orbit-update.log"
:fail
set "orbit_tries="
start "" "%~1"
:end
(goto) 2>nul & del "%~f0"
