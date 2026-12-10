# Orbit shell integration for PowerShell (pwsh 7+ and Windows PowerShell 5.1)
# Chains existing prompt (starship/oh-my-posh/custom) and PSReadLine handlers.

if ($global:__OrbitShellIntegrationLoaded) {
    return
}
$global:__OrbitShellIntegrationLoaded = $true
$global:__OrbitInCommand = $false
$global:__OrbitPrevLastExitCode = $null
$global:__OrbitStartTicks = $null

function global:__OrbitEscapeOsc {
    param([string]$Value)
    if ($null -eq $Value) {
        return ""
    }
    return $Value.Replace('\', '\x5c').Replace(';', '\x3b').Replace("`r", '\x0d').Replace("`n", '\x0a')
}

# Hook PSReadLine to capture the submitted command line and emit OSC 133;E + OSC 133;C
try {
    if (-not (Get-Module -Name PSReadLine -ErrorAction SilentlyContinue)) {
        Import-Module PSReadLine -ErrorAction SilentlyContinue | Out-Null
    }
    if (Get-Module -Name PSReadLine -ErrorAction SilentlyContinue) {
        $opts = Get-PSReadLineOption -ErrorAction SilentlyContinue
        if ($null -ne $opts -and ($opts.PSObject.Properties.Name -contains 'AddToHistoryHandler')) {
            $global:__OrbitOrigAddToHistory = $opts.AddToHistoryHandler
            Set-PSReadLineOption -AddToHistoryHandler {
                param([string]$line)
                if (-not [string]::IsNullOrWhiteSpace($line)) {
                    $esc = [char]0x1b
                    $bel = [char]0x07
                    $encoded = __OrbitEscapeOsc $line
                    $global:__OrbitInCommand = $true
                    $global:__OrbitStartTicks = [System.Diagnostics.Stopwatch]::GetTimestamp()
                    [Console]::Write("$esc]133;E;$encoded$bel$esc]133;C$bel")
                }
                if ($null -ne $global:__OrbitOrigAddToHistory) {
                    return (& $global:__OrbitOrigAddToHistory $line)
                }
                return $true
            }
        } else {
            # Legacy PSReadLine 1.2 fallback (Windows PowerShell 5.1 without updated PSReadLine)
            Set-PSReadLineKeyHandler -Key Enter -ScriptBlock {
                param($key, $arg)
                $line = $null
                $cursor = $null
                [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
                [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
                if (-not [string]::IsNullOrWhiteSpace($line)) {
                    $esc = [char]0x1b
                    $bel = [char]0x07
                    $encoded = __OrbitEscapeOsc $line
                    $global:__OrbitInCommand = $true
                    $global:__OrbitStartTicks = [System.Diagnostics.Stopwatch]::GetTimestamp()
                    [Console]::Write("$esc]133;E;$encoded$bel$esc]133;C$bel")
                }
            }
        }
    }
} catch {
    # Ignore PSReadLine errors in restricted or non-interactive hosts
}

# Wrap existing prompt function (preserving starship, oh-my-posh, posh-git, etc.)
$global:__OrbitOrigPrompt = $function:prompt

function global:prompt {
    $origDollarQuestion = $?
    $origLastExitCode = $global:LASTEXITCODE

    $esc = [char]0x1b
    $bel = [char]0x07
    $prefix = ""

    if ($global:__OrbitInCommand) {
        if (-not $origDollarQuestion) {
            if ($null -ne $origLastExitCode -and $origLastExitCode -ne 0) {
                $ec = $origLastExitCode
            } else {
                $ec = 1
            }
        } elseif ($null -ne $origLastExitCode -and $origLastExitCode -ne 0 -and $origLastExitCode -ne $global:__OrbitPrevLastExitCode) {
            $ec = $origLastExitCode
        } else {
            $ec = 0
        }
        if ($null -ne $global:__OrbitStartTicks) {
            $elapsedTicks = [System.Diagnostics.Stopwatch]::GetTimestamp() - $global:__OrbitStartTicks
            if ($elapsedTicks -ge 0) {
                $durationUs = [long](([decimal]$elapsedTicks * 1000000) / [decimal][System.Diagnostics.Stopwatch]::Frequency)
                $prefix += "$esc]133;D;$ec;dur_us=$durationUs$bel"
            } else {
                $prefix += "$esc]133;D;$ec$bel"
            }
        } else {
            $prefix += "$esc]133;D;$ec$bel"
        }
        $global:__OrbitInCommand = $false
        $global:__OrbitStartTicks = $null
    }
    $global:__OrbitPrevLastExitCode = $origLastExitCode

    try {
        $loc = Get-Location
        if ($null -ne $loc -and -not [string]::IsNullOrEmpty($loc.ProviderPath)) {
            $encCwd = __OrbitEscapeOsc $loc.ProviderPath
            $prefix += "$esc]633;P;Cwd=$encCwd$bel"
        }
    } catch {
    }

    $prefix += "$esc]133;A$bel"

    $innerPrompt = ""
    if ($null -ne $global:__OrbitOrigPrompt) {
        if ($origDollarQuestion) {
            $null = $true
        } else {
            try { Write-Error "" -ErrorAction SilentlyContinue } catch {}
        }
        $global:LASTEXITCODE = $origLastExitCode
        $innerPrompt = (& $global:__OrbitOrigPrompt)
    } else {
        $innerPrompt = "PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1)) "
    }

    $global:LASTEXITCODE = $origLastExitCode
    return "$prefix$innerPrompt$esc]133;B$bel"
}
