# Arkadia Save Manager read-only helper, adapted from Noamb15 (MIT).
# Only signed GET requests for the current account and GTA VI are allowed.
param([Parameter(Mandatory = $true)][ValidatePattern('^GTA6SaveToAnything-[0-9a-f]{32}$')][string]$PipeName)

$ErrorActionPreference = 'Stop'
$Gta6Scid = '00000000-0000-0000-0000-00007952987a'   # GTA VI (title 0x7952987A)
$ProfileUrl = 'https://profile.xboxlive.com/users/me/profile/settings?settings=Gamertag'
$KeepHeaders = @('etag', 'retry-after', 'x-err', 'x-ms-error-code', 'content-type', 'ms-cv', 'content-length')

function Get-Clean([string]$text) {
    # an error's text without addresses or anything that looks like a token
    $t = [regex]::Replace([string]$text, 'https?://\S+|eyJ[A-Za-z0-9_.-]+|[A-Za-z0-9_+/=-]{40,}', '[hidden]')
    if ($t.Length -gt 300) { $t = $t.Substring(0, 300) }
    return $t
}

function Test-SafePath([string]$url) {
    if ($url -match '[\\#\s]') { return $false }
    $path = $url.Split('?')[0]
    if ($path -match '\.\.|%2e|%2f|%5c|%00') { return $false }
    if ($path.Length -gt 8 -and $path.Substring(8).Contains('//')) { return $false }
    $u = $null
    if (-not [Uri]::TryCreate($url, [UriKind]::Absolute, [ref]$u)) { return $false }
    return $u.Scheme -eq 'https' -and $u.IsDefaultPort -and [string]::IsNullOrEmpty($u.UserInfo)
}

function Test-ReadRequest([string]$method, [string]$url, [byte[]]$body, [bool]$sign, [string]$storage, [string]$profile) {
    if ($method -cne 'GET' -or -not $sign -or ($null -ne $body -and $body.Length -gt 0)) { return $false }
    if (-not (Test-SafePath $url)) { return $false }
    $inStorage = $url -ceq $storage -or $url.StartsWith($storage + '/', [StringComparison]::Ordinal) -or $url.StartsWith($storage + '?', [StringComparison]::Ordinal)
    if (-not ($inStorage -or $url -ceq $profile)) { return $false }
    if ($url.StartsWith($storage + '/lock', [StringComparison]::OrdinalIgnoreCase)) { return $false }
    return $true
}

$pipe = $null; $http = $null; $manager = $null
try {
    $security = New-Object System.IO.Pipes.PipeSecurity
    $me = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $security.SetAccessRuleProtection($true, $false)
    $security.AddAccessRule((New-Object System.IO.Pipes.PipeAccessRule($me, [System.IO.Pipes.PipeAccessRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)))
    $pipe = New-Object System.IO.Pipes.NamedPipeServerStream($PipeName, [System.IO.Pipes.PipeDirection]::InOut, 1,
        [System.IO.Pipes.PipeTransmissionMode]::Byte, [System.IO.Pipes.PipeOptions]::Asynchronous, 65536, 65536, $security)
    $waiting = $pipe.WaitForConnectionAsync()
    if (-not $waiting.Wait(120000)) { exit 2 }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $reader = New-Object System.IO.StreamReader($pipe, $utf8, $false, 65536, $true)
    $writer = New-Object System.IO.StreamWriter($pipe, $utf8, 65536, $true)
    $writer.AutoFlush = $true
    function Send-Line($obj) { $writer.WriteLine(($obj | ConvertTo-Json -Depth 6 -Compress)) }

    # --- sign in with the Xbox app's account ---
    $stage = 'load'
    try {
        Add-Type -AssemblyName System.Runtime.WindowsRuntime
        Add-Type -AssemblyName System.Net.Http
        $ns = 'Microsoft.GamePlatform.Services.Identity.'
        $tail = ', Microsoft.GamePlatform.Services, ContentType=WindowsRuntime'
        $initType = [Type]::GetType($ns + 'XboxAuthInitializationArgs' + $tail, $true)
        $managerType = [Type]::GetType($ns + 'XboxAuthManager' + $tail, $true)
        $userType = [Type]::GetType($ns + 'User' + $tail, $true)
        $requestType = [Type]::GetType($ns + 'TokenRequest' + $tail, $true)
        $resultType = [Type]::GetType($ns + 'TokenRequestResult' + $tail, $true)
        $asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
            $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 } | Select-Object -First 1
        function Wait-Op($op, $type) {
            $task = $asTask.MakeGenericMethod($type).Invoke($null, @($op))
            if (-not $task.Wait(30000)) { throw 'The Xbox app took too long to answer' }
            return $task.Result
        }
        # the Xbox app's own sign-in (its Microsoft account client and its title)
        $init = [Activator]::CreateInstance($initType, [object[]]@('000000004424da1f', [uint32]704208617))
        $manager = [Activator]::CreateInstance($managerType, [object[]]@($init))
        $stage = 'signin'
        $user = Wait-Op ($manager.TryAddDefaultUserSilentlyAsync()) $userType
        if ($null -eq $user -or -not [string]$user.XuidStr) { throw 'not signed in' }
        $xuid = [string]$user.XuidStr
        if ($xuid -notmatch '^[0-9]{1,20}$') { throw 'not signed in' }
    } catch {
        $reason = if ($stage -eq 'signin') { 'not_signed_in' } else { 'xbox_app' }
        $deep = $_.Exception
        while ($null -ne $deep.InnerException) { $deep = $deep.InnerException }
        $code = '0x{0:X8}' -f ($deep.HResult -band 0xffffffffL)
        Send-Line @{ ok = $false; reason = $reason; detail = (Get-Clean ($deep.GetType().Name + ' ' + $code + ': ' + $deep.Message)) }
        exit 3
    }
    $storage = 'https://titlestorage.xboxlive.com/connectedstorage/users/xuid(' + $xuid + ')/scids/' + $Gta6Scid

    function New-Http {
        $h = New-Object System.Net.Http.HttpClientHandler
        $h.AllowAutoRedirect = $false
        $h.UseCookies = $false
        $c = New-Object System.Net.Http.HttpClient($h)
        $c.Timeout = [TimeSpan]::FromSeconds(60)
        $c.MaxResponseContentBufferSize = 64 * 1024 * 1024
        return $c
    }
    $http = New-Http

    function Invoke-Request($method, [string]$url, $headers, [byte[]]$body, [bool]$sign, [bool]$refresh) {
        if (-not (Test-ReadRequest $method $url $body $sign $storage $ProfileUrl)) { throw 'read-only request refused' }
        $msg = New-Object System.Net.Http.HttpRequestMessage((New-Object System.Net.Http.HttpMethod('GET')), $url)
        try {
            if ($null -ne $headers) {
                foreach ($p in $headers.PSObject.Properties) {
                    $n = ([string]$p.Name).ToLowerInvariant()
                    if ($n -notin @('x-xbl-contract-version','accept','accept-language','x-xbl-pfn','accept-encoding','ms-cv')) { throw 'refused header' }
                    $null = $msg.Headers.TryAddWithoutValidation([string]$p.Name, [string]$p.Value)
                }
            }
            if ($sign) {
                $req = [Activator]::CreateInstance($requestType, [object[]]@($method, $url))
                $req.IgnoreTitleIdentity = $true
                if ($refresh) {
                    $fr = $requestType.GetProperty('ForceRefresh')
                    if ($null -ne $fr -and $fr.CanWrite) { $fr.SetValue($req, $true, $null) }
                }

                $cred = Wait-Op ($user.GetTokenAndSignatureAsync($req)) $resultType
                $null = $msg.Headers.TryAddWithoutValidation('Authorization', [string]$cred.Token)
                if ($cred.Signature) { $null = $msg.Headers.TryAddWithoutValidation('Signature', [string]$cred.Signature) }
            }
            $resp = $script:http.SendAsync($msg).GetAwaiter().GetResult()
            try {
                $bytes = $resp.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult()
                $kept = @{}
                foreach ($h in $resp.Headers) {
                    $k = $h.Key.ToLowerInvariant()
                    if ($k -in $KeepHeaders) { $kept[$k] = ($h.Value -join ',') }
                }
                if ($resp.Content.Headers.ContentType) { $kept['content-type'] = [string]$resp.Content.Headers.ContentType }
                return @{ status = [int]$resp.StatusCode; headers = $kept; body = [Convert]::ToBase64String($bytes) }
            } finally { $resp.Dispose() }
        } finally { $msg.Dispose() }
    }

    # --- check the sign-in with Xbox Live itself, then say hello ---
    try {
        $r = Invoke-Request 'GET' $ProfileUrl ([pscustomobject]@{ 'x-xbl-contract-version' = '2'; 'Accept' = 'application/json' }) $null $true $false
        if ($r.status -eq 401 -or $r.status -eq 403) {
            $r = Invoke-Request 'GET' $ProfileUrl ([pscustomobject]@{ 'x-xbl-contract-version' = '2'; 'Accept' = 'application/json' }) $null $true $true
        }
        if ($r.status -ne 200) { throw ('Xbox Live answered ' + $r.status) }
        $profile = [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($r.body)) | ConvertFrom-Json
        if ([string]$profile.profileUsers[0].id -ne $xuid) { throw 'Xbox Live named another account' }
        $tag = [string]$user.Gamertag
        foreach ($s in $profile.profileUsers[0].settings) { if ($s.id -eq 'Gamertag' -and $s.value) { $tag = [string]$s.value } }
    } catch {
        Send-Line @{ ok = $false; reason = 'xbox_live'; detail = (Get-Clean $_.Exception.Message) }
        exit 4
    }
    Send-Line @{ ok = $true; xuid = $xuid; gamertag = $tag }

    # --- requests from the app, one per line ---
    while ($pipe.IsConnected) {
        $line = $reader.ReadLine()
        if ($null -eq $line) { break }
        $q = $line | ConvertFrom-Json
        if ($q.close -eq $true) { Send-Line @{ closed = $true }; break }
        try {
            if ([string]$q.method -cne 'GET' -or $q.sign -ne $true -or [string]$q.body -ne '') { throw 'read-only GET required' }
            $url = [string]$q.url
            if ($q.fresh -eq $true) { $old = $http; $http = New-Http; try { $old.Dispose() } catch {} }
            $reply = Invoke-Request 'GET' $url $q.headers $null $true ($q.refresh -eq $true)
        } catch {
            $deep = $_.Exception
            while ($null -ne $deep.InnerException) { $deep = $deep.InnerException }
            $reply = @{ error = (Get-Clean $deep.Message); kind = $deep.GetType().Name }
        }
        Send-Line $reply
    }
} catch {
    exit 1
} finally {
    if ($null -ne $http) { try { $http.Dispose() } catch {} }
    if ($null -ne $manager) { try { $manager.Dispose() } catch {} }
    if ($null -ne $pipe) { $pipe.Dispose() }
}
