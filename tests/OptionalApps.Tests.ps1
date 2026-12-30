#Requires -Modules Pester

BeforeAll {
    $script:Root = Split-Path $PSScriptRoot -Parent
    Import-Module (Join-Path $script:Root 'module\Winarchy\Winarchy.psd1') -Force
    $script:PriorLog = $env:WINARCHY_TEST_LOG
    $env:WINARCHY_TEST_LOG = Join-Path ([IO.Path]::GetTempPath()) "winarchy-tests-$PID.log"
}

AfterAll {
    Remove-Item $env:WINARCHY_TEST_LOG, "$env:WINARCHY_TEST_LOG.1" -ErrorAction SilentlyContinue
    $env:WINARCHY_TEST_LOG = $script:PriorLog
}

Describe 'Get-WinarchyBrowserExe' {
    It 'falls back when the default browser is Zen' {
        InModuleScope Winarchy {
            Mock Get-ItemProperty { [pscustomobject]@{ ProgId = 'ZenURL' } } -ParameterFilter { "$Path" -like '*UserChoice' }
            Mock Get-ItemProperty { [pscustomobject]@{ '(default)' = '"C:\Program Files\Zen Browser\zen.exe" -osint -url "%1"' } } -ParameterFilter { "$Path" -like '*ZenURL\shell\open\command' }
            Mock Test-Path { "$Path" -like '*\Google\Chrome\Application\chrome.exe' }
            Get-WinarchyBrowserExe | Should -Be "$env:ProgramFiles\Google\Chrome\Application\chrome.exe"
        }
    }

    It 'returns a Chromium default browser' {
        InModuleScope Winarchy {
            Mock Get-ItemProperty { [pscustomobject]@{ ProgId = 'BraveHTML' } } -ParameterFilter { "$Path" -like '*UserChoice' }
            Mock Get-ItemProperty { [pscustomobject]@{ '(default)' = '"C:\Apps\Brave\brave.exe" -- "%1"' } } -ParameterFilter { "$Path" -like '*BraveHTML\shell\open\command' }
            Mock Test-Path { $true }
            Get-WinarchyBrowserExe | Should -Be 'C:\Apps\Brave\brave.exe'
        }
    }
}

Describe 'Install-WinarchyWebapp without a browser' {
    It 'throws pointing at ImputNet.Helium' {
        InModuleScope Winarchy {
            Mock Get-ItemProperty { throw 'no association' }
            Mock Test-Path { $false }
            Mock Get-WinarchyWebappsDir { throw 'no shortcut must be created' }
            { Install-WinarchyWebapp -Name 'Mail' -Url 'https://example.com' } | Should -Throw '*ImputNet.Helium*'
        }
    }
}

Describe 'Start-WinarchyTool' {
    BeforeEach {
        InModuleScope Winarchy {
            Mock Start-Process {}
            Mock Initialize-WinarchyCleanerSettings {}
            Mock winget { $script:WingetRan = $true; $global:LASTEXITCODE = 0 }
            $script:WingetRan = $false
        }
    }

    It 'launches an installed tool without asking' {
        InModuleScope Winarchy {
            Mock Resolve-Path { [pscustomobject]@{ Path = 'C:\Fake\WinDirStat.exe' } }
            Mock Confirm-WinarchyToolInstall { $true }
            Start-WinarchyTool -Name disk
            Should -Invoke Start-Process -Times 1 -Exactly -ParameterFilter { "$FilePath" -eq 'C:\Fake\WinDirStat.exe' }
            Should -Invoke Confirm-WinarchyToolInstall -Times 0
            Should -Invoke winget -Times 0
        }
    }

    It 'does nothing when the user declines the install' {
        InModuleScope Winarchy {
            Mock Resolve-Path {}
            Mock Confirm-WinarchyToolInstall { $false }
            Start-WinarchyTool -Name disk
            Should -Invoke Confirm-WinarchyToolInstall -Times 1 -Exactly
            Should -Invoke winget -Times 0
            Should -Invoke Start-Process -Times 0
        }
    }

    It 'installs <Id> and launches it when the user accepts <Name>' -ForEach @(
        @{ Name = 'clean'; Id = 'Builtbybel.FluentCleaner' }
        @{ Name = 'disk'; Id = 'WinDirStat.WinDirStat' }
        @{ Name = 'share'; Id = 'LocalSend.LocalSend' }
    ) {
        InModuleScope Winarchy -Parameters @{ Name = $Name; Id = $Id } {
            param($Name, $Id)
            Mock Resolve-Path { if ($script:WingetRan) { [pscustomobject]@{ Path = 'C:\Fake\tool.exe' } } }
            Mock Confirm-WinarchyToolInstall { $true }
            Start-WinarchyTool -Name $Name
            Should -Invoke winget -Times 1 -Exactly -ParameterFilter { ($args -join ' ') -like "install --id $Id --exact*" }
            Should -Invoke Start-Process -Times 1 -Exactly -ParameterFilter { "$FilePath" -eq 'C:\Fake\tool.exe' }
        }
    }
}

Describe 'PDF4QT on demand' {
    BeforeAll {
        $src = New-Item -ItemType Directory (Join-Path $TestDrive 'src')
        Set-Content (Join-Path $src 'Pdf4QtEditor.exe') 'fake'
        $script:Zip = Join-Path $TestDrive 'fake.zip'
        Compress-Archive (Join-Path $src '*') $script:Zip
    }

    It 'installs only a download that matches the pinned hash' {
        InModuleScope Winarchy -Parameters @{ Zip = $script:Zip } {
            param($Zip)
            $script:FakeZip = $Zip
            Mock Invoke-WebRequest { Copy-Item $script:FakeZip $OutFile }
            Mock Get-WinarchyPdfPin { @{ version = '1.0'; sha256 = '0' * 64 } }
            $root = Join-Path $TestDrive 'pdf'
            { Install-WinarchyPdf -Root $root } | Should -Throw '*does not match*'
            Join-Path $root '1.0' | Should -Not -Exist

            $script:Hash = (Get-FileHash $Zip).Hash.ToLower()
            Mock Get-WinarchyPdfPin { @{ version = '1.0'; sha256 = $script:Hash } }
            Install-WinarchyPdf -Root $root
            Join-Path $root '1.0\Pdf4QtEditor.exe' | Should -Exist
        }
    }
}

Describe 'FluentCleaner settings' {
    It 'seeds exclusions and respects existing ones' {
        InModuleScope Winarchy {
            $path = Join-Path $TestDrive 'fc\settings.json'
            Initialize-WinarchyCleanerSettings -Path $path
            $s = Get-Content $path -Raw | ConvertFrom-Json
            $s.GlobalExclusionsEnabled | Should -BeTrue
            $s.GlobalExclusions | Should -Contain 'PATH|%LocalAppData%\imput\Helium\User Data\WidevineCdm'
            Set-Content $path '{"Backdrop":"mica","GlobalExclusions":["PATH|C:/mine"]}'
            Initialize-WinarchyCleanerSettings -Path $path
            (Get-Content $path -Raw | ConvertFrom-Json).GlobalExclusions | Should -Be 'PATH|C:/mine'
        }
    }
}
