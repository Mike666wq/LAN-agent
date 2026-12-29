# Privileged TUN + anti-SMHNR-leak NRPT DNS helper for Home Agent (Windows).
# Launched ONCE per session with elevation; watches stop.flag, ParentPid, and EasyTier PID
# so Stop/Quit needs ZERO extra UAC prompts and always removes NRPT DNS rules cleanly.

param(
    [Parameter(Mandatory=$true)][string]$StateDir,
    [Parameter(Mandatory=$true)][int]$ParentPid,
    [Parameter(Mandatory=$true)][string]$CoreBin,
    [Parameter(Mandatory=$true)][string]$CliBin,
    [Parameter(Mandatory=$true)][string]$GatewayEtIp,
    [string]$TunName = "HomeAgentTUN",
    [string]$RpcPortal = "127.0.0.1:15889"
)

$ErrorActionPreference = "Continue"

$LogFile = Join-Path $StateDir "easytier.log"
$OutLogFile = Join-Path $StateDir "easytier.out.log"
$ErrLogFile = Join-Path $StateDir "easytier.err.log"
$PidFile = Join-Path $StateDir "easytier.pid"
$ArgsFile = Join-Path $StateDir "args.list"
$SecretFile = Join-Path $StateDir "secret.env"
$StopFile = Join-Path $StateDir "stop.flag"
$DnsActiveFlag = Join-Path $StateDir "dns_active.flag"
$HelperStatusFile = Join-Path $StateDir "helper.status"
$HelperPidFile = Join-Path $StateDir "helper.pid"
$NrptComment = "HomeAgentDNS"
$FailedStatus = ""
$AddedSplitRoutes = @()
$AddedBypassRoutes = @()

function Test-PublicIpv4([string]$Ip) {
    if ($Ip -notmatch '^\d{1,3}(\.\d{1,3}){3}$') { return $false }
    $parts = $Ip.Split('.') | ForEach-Object { [int]$_ }
    if ($parts | Where-Object { $_ -lt 0 -or $_ -gt 255 }) { return $false }
    $a = $parts[0]; $b = $parts[1]
    if ($a -eq 10 -or $a -eq 127 -or $a -eq 0) { return $false }
    if ($a -eq 192 -and $b -eq 168) { return $false }
    if ($a -eq 172 -and $b -ge 16 -and $b -le 31) { return $false }
    if ($a -eq 169 -and $b -eq 254) { return $false }
    return $true
}

function Remove-AddedRoutes {
    foreach ($rt in $AddedSplitRoutes) {
        try {
            Remove-NetRoute -DestinationPrefix $rt.Prefix -InterfaceIndex $rt.IfIndex -Confirm:$false -ErrorAction SilentlyContinue
        } catch {}
    }
    foreach ($rt in $AddedBypassRoutes) {
        try {
            Remove-NetRoute -DestinationPrefix $rt.Prefix -InterfaceIndex $rt.IfIndex -NextHop $rt.NextHop -Confirm:$false -ErrorAction SilentlyContinue
        } catch {}
    }
    if ($AddedSplitRoutes.Count -gt 0 -or $AddedBypassRoutes.Count -gt 0) {
        Write-Log "Removed $($AddedSplitRoutes.Count) split route(s) and $($AddedBypassRoutes.Count) bypass route(s)."
    }
}

New-Item -ItemType Directory -Force -Path $StateDir | Out-Null
[System.IO.File]::WriteAllText($HelperPidFile, "$PID")
[System.IO.File]::WriteAllText($HelperStatusFile, "starting")

function Write-Log([string]$Msg) {
    $ts = Get-Date -Format "HH:mm:ss"
    Add-Content -LiteralPath $LogFile -Value "[$ts] [tun-helper] $Msg" -Encoding UTF8
}

function Remove-HomeAgentDns {
    try {
        $rules = Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object { $_.Comment -eq $NrptComment }
        foreach ($r in $rules) {
            Remove-DnsClientNrptRule -Name $r.Name -Force -ErrorAction SilentlyContinue
        }
        ipconfig /flushdns | Out-Null
        if (Test-Path -LiteralPath $DnsActiveFlag) {
            Remove-Item -LiteralPath $DnsActiveFlag -Force -ErrorAction SilentlyContinue
        }
        Write-Log "Removed HomeAgentDNS NRPT rules and flushed DNS cache."
    } catch {
        Write-Log "WARN: Failed to clean up NRPT rules: $_"
    }
}

$EtProc = $null
try {
    # Read ET_NETWORK_SECRET into env then immediately delete secret.env
    if (Test-Path -LiteralPath $SecretFile) {
        $env:ET_NETWORK_SECRET = [System.IO.File]::ReadAllText($SecretFile, [System.Text.Encoding]::UTF8).TrimEnd("`r", "`n")
        Remove-Item -LiteralPath $SecretFile -Force -ErrorAction SilentlyContinue
    }

    if (-not (Test-Path -LiteralPath $ArgsFile)) {
        Write-Log "ERROR: Missing args.list at $ArgsFile"
        $FailedStatus = "error:missing_args"
        [System.IO.File]::WriteAllText($HelperStatusFile, $FailedStatus)
        exit 1
    }

    $ArgLines = Get-Content -LiteralPath $ArgsFile -Encoding UTF8 | Where-Object { $_ -ne $null -and $_ -ne "" }
    if (-not $ArgLines -or $ArgLines.Count -eq 0) {
        Write-Log "ERROR: Empty args.list"
        $FailedStatus = "error:empty_args"
        [System.IO.File]::WriteAllText($HelperStatusFile, $FailedStatus)
        exit 1
    }

    # Properly quote args for Windows CreateProcess
    $QuotedArgs = $ArgLines | ForEach-Object {
        $a = $_
        if ($a -match '[\s"]') {
            '"' + ($a -replace '"', '\"') + '"'
        } else {
            $a
        }
    }
    $ArgString = $QuotedArgs -join " "

    Write-Log "Starting easytier-core.exe (TUN=$TunName, ParentPid=$ParentPid, RPC=$RpcPortal)..."
    $EtProc = Start-Process -FilePath $CoreBin -ArgumentList $ArgString -NoNewWindow -PassThru `
        -RedirectStandardOutput $OutLogFile -RedirectStandardError $ErrLogFile
    [System.IO.File]::WriteAllText($PidFile, "$($EtProc.Id)")

    # Wait up to 25s for gateway peer to appear before setting DNS / NRPT
    $Ready = $false
    for ($i = 0; $i -lt 50; $i++) {
        if (Test-Path -LiteralPath $StopFile) {
            Write-Log "Stop requested during startup."
            break
        }
        if ($EtProc.HasExited) {
            try { $EtProc.WaitForExit() } catch {}
            $ExitCode = $EtProc.ExitCode
            $LastErr = ""
            if (Test-Path -LiteralPath $ErrLogFile) {
                $LastErr = (Get-Content -LiteralPath $ErrLogFile -Encoding UTF8 -Tail 5 | Out-String).Trim()
            }
            Write-Log "ERROR: easytier-core.exe exited early (code=$ExitCode). $LastErr"
            $FailedStatus = "error:core_exited"
            [System.IO.File]::WriteAllText($HelperStatusFile, $FailedStatus)
            break
        }
        if (-not (Get-Process -Id $ParentPid -ErrorAction SilentlyContinue)) {
            Write-Log "Parent process exited during startup."
            break
        }
        $PeerOut = & $CliBin -p $RpcPortal peer 2>$null | Out-String
        if ($PeerOut -and $PeerOut.Contains($GatewayEtIp)) {
            $Ready = $true
            Write-Log "Gateway peer $GatewayEtIp detected."
            break
        }
        Start-Sleep -Milliseconds 500
    }

    if ($Ready -and -not $EtProc.HasExited -and -not (Test-Path -LiteralPath $StopFile)) {
        try {
            # Add /32 bypass routes via the active physical gateway for public peer IPs (e.g. relay)
            # so EasyTier control traffic never loops into the /1 split routes.
            $tun = Get-NetAdapter -Name $TunName -ErrorAction SilentlyContinue
            $connectedIfs = (Get-NetIPInterface -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.ConnectionState -eq "Connected" }).ifIndex
            $physRoute = Get-NetRoute -DestinationPrefix "0.0.0.0/0" -AddressFamily IPv4 -ErrorAction SilentlyContinue |
                Where-Object { $_.NextHop -ne "0.0.0.0" -and ($null -eq $tun -or $_.InterfaceIndex -ne $tun.ifIndex) -and ($connectedIfs -contains $_.InterfaceIndex) } |
                Sort-Object { $_.RouteMetric + $_.InterfaceMetric } |
                Select-Object -First 1
            if ($physRoute) {
                $peerIps = @()
                for ($k = 0; $k -lt ($ArgLines.Count - 1); $k++) {
                    if ($ArgLines[$k] -eq "-p") {
                        $uri = [string]$ArgLines[$k + 1]
                        if ($uri -match '^[a-zA-Z0-9+.-]+://([^:/]+)') {
                            $h = $Matches[1]
                            if (Test-PublicIpv4 $h) { $peerIps += $h }
                        }
                    }
                }
                $peerIps = $peerIps | Select-Object -Unique
                foreach ($bip in $peerIps) {
                    $pref = "$bip/32"
                    if (-not (Get-NetRoute -DestinationPrefix $pref -InterfaceIndex $physRoute.InterfaceIndex -ErrorAction SilentlyContinue)) {
                        New-NetRoute -DestinationPrefix $pref -InterfaceIndex $physRoute.InterfaceIndex -NextHop $physRoute.NextHop -RouteMetric 5 -PolicyStore ActiveStore | Out-Null
                        $AddedBypassRoutes += @{ Prefix = $pref; IfIndex = $physRoute.InterfaceIndex; NextHop = $physRoute.NextHop }
                        Write-Log "Added bypass route $pref -> $($physRoute.InterfaceAlias) ($($physRoute.NextHop))."
                    }
                }
            }

            # Ensure 0.0.0.0/1 and 128.0.0.0/1 exist on HomeAgentTUN so longest-prefix /1 beats DHCP /0
            # regardless of EasyTier's RouteMetric=9000 on Windows.
            if ($tun) {
                foreach ($sp in @("0.0.0.0/1", "128.0.0.0/1")) {
                    if (-not (Get-NetRoute -DestinationPrefix $sp -InterfaceIndex $tun.ifIndex -ErrorAction SilentlyContinue)) {
                        New-NetRoute -DestinationPrefix $sp -InterfaceIndex $tun.ifIndex -NextHop "0.0.0.0" -RouteMetric 5 -PolicyStore ActiveStore | Out-Null
                        $AddedSplitRoutes += @{ Prefix = $sp; IfIndex = $tun.ifIndex }
                        Write-Log "Added split route $sp -> $TunName (ifIndex=$($tun.ifIndex))."
                    }
                }
            }

            & netsh interface ip set dns name="$TunName" static "$GatewayEtIp" primary | Out-Null
            Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object { $_.Comment -eq $NrptComment } |
                ForEach-Object { Remove-DnsClientNrptRule -Name $_.Name -Force -ErrorAction SilentlyContinue }
            Add-DnsClientNrptRule -Namespace "." -NameServers @($GatewayEtIp) -Comment $NrptComment | Out-Null
            ipconfig /flushdns | Out-Null
            [System.IO.File]::WriteAllText($DnsActiveFlag, "nrpt:$TunName")
            Write-Log "Configured $TunName DNS + NRPT catch-all -> $GatewayEtIp (anti-SMHNR leak)."
        } catch {
            Write-Log "WARN: Failed to configure split routes / NRPT DNS rule: $_"
        }
    } elseif (-not $Ready) {
        Write-Log "WARN: Gateway peer $GatewayEtIp not ready within 25s; DNS left untouched."
    }

    if (-not $EtProc.HasExited -and -not (Test-Path -LiteralPath $StopFile)) {
        [System.IO.File]::WriteAllText($HelperStatusFile, "running")
        while ($true) {
            if (Test-Path -LiteralPath $StopFile) {
                Write-Log "Stop flag received."
                break
            }
            if (-not (Get-Process -Id $ParentPid -ErrorAction SilentlyContinue)) {
                Write-Log "Parent app exited; tearing down TUN and restoring DNS."
                break
            }
            if ($EtProc.HasExited) {
                try { $EtProc.WaitForExit() } catch {}
                $FailedStatus = "error:core_crashed"
                Write-Log "easytier-core.exe exited unexpectedly (code=$($EtProc.ExitCode)); restoring DNS."
                break
            }
            Start-Sleep -Milliseconds 500
        }
    }
} finally {
    if (-not $FailedStatus) {
        [System.IO.File]::WriteAllText($HelperStatusFile, "stopping")
    }
    if ($EtProc -and -not $EtProc.HasExited) {
        Write-Log "Stopping easytier-core.exe (pid=$($EtProc.Id))..."
        try { Stop-Process -Id $EtProc.Id -Force -ErrorAction SilentlyContinue } catch {}
    }
    Remove-AddedRoutes
    Remove-HomeAgentDns
    foreach ($f in @($PidFile, $SecretFile, $StopFile, $HelperPidFile)) {
        if (Test-Path -LiteralPath $f) {
            Remove-Item -LiteralPath $f -Force -ErrorAction SilentlyContinue
        }
    }
    if ($FailedStatus) {
        [System.IO.File]::WriteAllText($HelperStatusFile, $FailedStatus)
    } else {
        [System.IO.File]::WriteAllText($HelperStatusFile, "stopped")
    }
    Write-Log "Windows TUN helper exited cleanly."
}
