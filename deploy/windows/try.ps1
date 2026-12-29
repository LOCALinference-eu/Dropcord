# Nainstaluje sestavený balíček, spustí ho, přeinstaluje za běhu a zase odebere.
# Jen pro počítač, na kterém Dropcord nikdo nepoužívá.
param([string]$Cpu)
$ErrorActionPreference = "Stop"
Set-Location "$PSScriptRoot/../.."
$shots = New-Item -ItemType Directory -Force dist/zkouska
$env:DROPCORD_DATA_DIR = Join-Path $env:TEMP "dropcord-zkouska"
$setup = (Get-Item "dist/Dropcord-*-windows-$Cpu-setup.exe").FullName
$folder = "$env:LOCALAPPDATA\Programs\Dropcord"
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Dropcord.lnk"
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Dropcord"

function Save-Screen($name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object Drawing.Bitmap $area.Width, $area.Height
    $graphics = [Drawing.Graphics]::FromImage($image)
    $graphics.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save("$shots\$name.png")
}
function Assert-True($what, $value) {
    if (-not $value) { try { Save-Screen "chyba" } catch {}; Write-Output "CHYBA: $what"; exit 1 }
    Write-Output "OK $what"
}
function Wait-For($what, [scriptblock]$test) {
    for ($i = 0; $i -lt 60; $i++) { if (& $test) { break }; Start-Sleep -Milliseconds 500 }
    Assert-True $what (& $test)
}
function Get-App { Get-Process dropcord-desktop -ErrorAction SilentlyContinue }
function Install-App { (Start-Process $setup /S -Wait -PassThru).ExitCode -eq 0 }

Assert-True "instalace" (Install-App)
Assert-True "soubory" ((Get-ChildItem $folder).Count -eq 6)
Assert-True "nabídka Start" (Test-Path $shortcut)
Assert-True "seznam programů, verze $((Get-ItemProperty $entry).DisplayVersion)" ((Get-ItemProperty $entry).DisplayName -eq "Dropcord")

Start-Process "$folder\dropcord-desktop.exe"
Wait-For "okno" { (Get-App).MainWindowTitle -eq "Dropcord" }
Wait-For "prohlížeč v okně" { Get-Process msedgewebview2 -ErrorAction SilentlyContinue }
Start-Sleep 5
Save-Screen "okno"
Assert-True "instalace přes běžící aplikaci" (Install-App)
Assert-True "běžící aplikace se před ní ukončila" (-not (Get-App))

Start-Process "$folder\dropcord-desktop.exe" --hidden
Wait-For "aplikace před aktualizací" { Get-App }
Start-Sleep 3
$before = (Get-App).Id
Assert-True "instalátor spuštěný aktualizací" ((Start-Process $setup "/S /UPDATE" -Wait:$false -PassThru) -ne $null)
Wait-For "po aktualizaci se aplikace otevřela znovu" { $now = Get-App; $now -and $now.Id -ne $before -and $now.MainWindowTitle -eq "Dropcord" }
$before = (Get-App).Id
Assert-True "instalátor spuštěný aktualizací v klidu" ((Start-Process $setup "/S /UPDATE /HIDDEN" -Wait:$false -PassThru) -ne $null)
Wait-For "po aktualizaci v klidu aplikace běží znovu" { $now = Get-App; $now -and $now.Id -ne $before }
Start-Sleep 5
Assert-True "a je bez okna" ((Get-App).MainWindowTitle -ne "Dropcord")
Start-Process "$folder\dropcord-desktop.exe" --quit -Wait
Wait-For "ukončení po aktualizaci" { -not (Get-App) }

Start-Process "$folder\dropcord-desktop.exe" --hidden
Wait-For "spuštění na pozadí" { Get-App }
Start-Sleep 3
Start-Process "$folder\dropcord-desktop.exe" --quit -Wait
Wait-For "ukončení" { -not (Get-App) }

& "$folder\dropcord.exe" --version
& "$folder\dropcord.exe" relays
& "$folder\dropcord.exe" status --json

Expand-Archive "dist/Dropcord-*-windows-$Cpu.zip" "$env:TEMP\dropcord-zip"
& "$env:TEMP\dropcord-zip\Dropcord\dropcord.exe" --version
Assert-True "program ze ZIPu" ($LASTEXITCODE -eq 0)

Start-Process "$folder\uninstall.exe" /S -Wait
Wait-For "odebrání" { -not (Test-Path $folder) }
Assert-True "nic po něm nezbylo" (-not (Test-Path $shortcut) -and -not (Test-Path $entry))
Write-Output "$([Environment]::OSVersion.VersionString), $env:PROCESSOR_ARCHITECTURE"
exit 0
