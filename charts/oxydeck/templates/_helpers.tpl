{{- define "oxydeck.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "oxydeck.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "oxydeck.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "oxydeck.selectorLabels" -}}
app.kubernetes.io/name: {{ include "oxydeck.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{- define "oxydeck.labels" -}}
helm.sh/chart: {{ include "oxydeck.chart" . }}
{{ include "oxydeck.selectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{- define "oxydeck.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "oxydeck.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{- define "oxydeck.secretName" -}}
{{- default (include "oxydeck.fullname" .) .Values.secret.existingSecret }}
{{- end }}

{{- define "oxydeck.image" -}}
{{- if .Values.image.digest }}
{{- printf "%s@%s" .Values.image.repository .Values.image.digest }}
{{- else }}
{{- printf "%s:%s" .Values.image.repository (default .Chart.AppVersion .Values.image.tag) }}
{{- end }}
{{- end }}

{{/* Keys of the Secret that Oxydeck needs with these values, one per line. */}}
{{- define "oxydeck.secretKeys" -}}
{{ .Values.secret.keys.secretKey }}
{{- if .Values.oxydeck.oidc.issuer }}
{{ .Values.secret.keys.oidcClientSecret }}
{{- end }}
{{- if .Values.oxydeck.adminUser }}
{{ .Values.secret.keys.adminPasswordHash }}
{{- end }}
{{- end }}

{{/* Fail early on settings Oxydeck would refuse at start. */}}
{{- define "oxydeck.validate" -}}
{{- if .Values.secret.existingSecret }}
{{- /* Empty without a cluster (helm template, Argo CD) or if the Secret does not exist yet: nothing to check then. */}}
{{- $found := lookup "v1" "Secret" .Release.Namespace .Values.secret.existingSecret }}
{{- if $found }}
{{- range $key := splitList "\n" (include "oxydeck.secretKeys" .) }}
{{- if not (get ($found.data | default dict) $key) }}
{{- fail (printf "the Secret %s has no value for the key %s, needed with these settings" $.Values.secret.existingSecret $key) }}
{{- end }}
{{- end }}
{{- end }}
{{- end }}
{{- if not .Values.secret.existingSecret }}
{{- if not .Values.secret.secretKey }}
{{- fail "secret.secretKey is required (`oxydeck gen-key`), or set secret.existingSecret" }}
{{- end }}
{{- if and .Values.oxydeck.oidc.issuer (not .Values.secret.oidcClientSecret) }}
{{- fail "secret.oidcClientSecret is required with oxydeck.oidc.issuer" }}
{{- end }}
{{- if and .Values.oxydeck.adminUser (not .Values.secret.adminPasswordHash) }}
{{- fail "secret.adminPasswordHash is required with oxydeck.adminUser (`oxydeck hash-password`)" }}
{{- end }}
{{- if and .Values.secret.adminPasswordHash (not .Values.oxydeck.adminUser) }}
{{- fail "oxydeck.adminUser is required with secret.adminPasswordHash" }}
{{- end }}
{{- end }}
{{- if .Values.oxydeck.oidc.issuer }}
{{- if or (not .Values.oxydeck.oidc.clientId) (not .Values.oxydeck.oidc.allowedGroup) }}
{{- fail "oxydeck.oidc.clientId and oxydeck.oidc.allowedGroup are required with oxydeck.oidc.issuer" }}
{{- end }}
{{- end }}
{{- end }}
