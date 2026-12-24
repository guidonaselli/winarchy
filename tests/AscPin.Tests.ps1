BeforeAll {
    Import-Module (Join-Path (Split-Path $PSScriptRoot -Parent) 'module/Winarchy/Winarchy.psd1') -Force
}

Describe 'rules sync' {
    It 'moves the ASC pin without touching the binaries'' pins' {
        InModuleScope Winarchy {
            $lock = "[asc]`r`nrepo = `"a/b`"`r`ncommit = `"old`"`r`ndate = `"2020-01-01`"`r`nsha256 = `"old`"`r`n`r`n[shell]`r`nsha256 = `"keep`"`r`n"
            Set-WinarchyAscPin -Text $lock -Commit 'new' -Date '2026-12-24' -Sha256 'hash' |
                Should -BeExactly "[asc]`r`nrepo = `"a/b`"`r`ncommit = `"new`"`r`ndate = `"2026-12-24`"`r`nsha256 = `"hash`"`r`n`r`n[shell]`r`nsha256 = `"keep`"`r`n"
        }
    }
}
