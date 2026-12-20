# Upload package files to the GitLab Generic Package Registry for the current
# tag so that release links stay permanent after job artifacts expire.
#
# No-op outside tag pipelines.
param(
    [string]$Dir = "dist"
)

$ErrorActionPreference = "Stop"

if (-not $env:CI_COMMIT_TAG) {
    Write-Host "Not a tag pipeline (CI_COMMIT_TAG is empty); skipping package upload."
    exit 0
}

if (-not $env:CI_API_V4_URL -or -not $env:CI_PROJECT_ID -or -not $env:CI_JOB_TOKEN) {
    throw "CI_API_V4_URL, CI_PROJECT_ID and CI_JOB_TOKEN are required"
}

$UploadUrl = "$env:CI_API_V4_URL/projects/$env:CI_PROJECT_ID/packages/generic/rabby-terminal/$env:CI_COMMIT_TAG"
$Files = Get-ChildItem -Path $Dir -File
if (-not $Files) {
    throw "No files found in $Dir"
}

foreach ($File in $Files) {
    $Uri = "$UploadUrl/$($File.Name)"
    $Headers = @{ "JOB-TOKEN" = $env:CI_JOB_TOKEN }

    $Exists = $false
    try {
        $Response = Invoke-WebRequest -Uri $Uri -Method Head -Headers $Headers -UseBasicParsing -ErrorAction Stop
        if ($Response.StatusCode -eq 200) {
            $Exists = $true
        }
    }
    catch {
        $Exists = $false
    }

    if ($Exists) {
        Write-Host "Already uploaded: $($File.Name) (skipping)"
        continue
    }

    Write-Host "Uploading $($File.Name) -> $Uri"
    Invoke-RestMethod -Uri $Uri -Method Put -InFile $File.FullName -Headers $Headers | Out-Null
}