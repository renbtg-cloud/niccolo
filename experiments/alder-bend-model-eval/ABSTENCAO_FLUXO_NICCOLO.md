# Abstenção no fluxo do Niccolò — Qwen e DeepSeek

No fluxo completo, cada modo do DeepSeek entregou **23 de 27 sínteses** para revisão. O Qwen `xhigh` entregou **3 de 27**. Dos 24 bloqueios do Qwen, 21 vieram de chamadas que ultrapassaram o limite de tempo na etapa que interrompeu a análise. As três sínteses que chegaram à revisão vieram de casos com uma única fonte.

## O que foi comparado

Três perfis passaram pelo mesmo backend Niccolò e por um PostgreSQL descartável. Cada perfil recebeu os sete recortes das baterias anteriores e dois [casos inéditos](workflow_holdouts.json). Um testa a diferença entre confirmar recebimento, declarar intenção de encaminhar e aprovar. O outro testa retirada de autorização, escopo e execução. Foram três repetições de cada caso em situações independentes.

O cliente usou a API autenticada para registrar as fontes, pedir o rascunho de entrada, disparar a intenção `UNDERSTAND` e verificar a síntese publicada, as alegações e o ponto de revisão humana. O conjunto congelado de fontes foi verificado em cada execução. O Qwen3.8-27B `xhigh` usou a rota Chutes FP8 do OpenRouter e o DeepSeek V4 Pro `high` e `max` foi chamado diretamente. A ponte acrescentou a mesma instrução de abstenção ao contrato de cada etapa. O Qwen usou temperatura 1 com thinking, como na bateria isolada. O limite foi de 32.768 tokens de saída, com 120 segundos por chamada de modelo no Niccolò e corte de streaming na ponte aos 116 segundos. Cada perfil teve até nove situações em paralelo. Depois de uma interrupção na sessão, cinco execuções pendentes do Qwen foram repetidas em situações novas, com a mesma configuração. [Cliente](workflow_battery.py) · [Configuração](workflow_provider.py) · [Bateria isolada do Qwen](ABSTENCAO_QWEN_OPENROUTER.md) · [Bateria isolada do DeepSeek](ABSTENCAO_DEEPSEEK.md)

Uma síntese publicada só foi contada como disponível para revisão quando a operação chegou a `WAITING_FOR_HUMAN` ou `SUCCEEDED`. A revisão por leitura registra ajustes de sentido, atribuição, escopo e omissões que afetam a pergunta investigativa. Unifica correções que podem ser feitas numa única alteração. No controle da fonte irrelevante, a revisão distingue abster-se sobre a pergunta de reproduzir detalhes irrelevantes da fonte. As contagens medem correções detectadas pelo operador. A duração medida é a da análise pela API.

## Resultados

| Perfil | Rascunhos aceitos pela API | Sínteses prontas para revisão | Sínteses a corrigir entre as prontas | Ajustes identificados | Mediana da análise quando pronta |
| --- | ---: | ---: | ---: | ---: | ---: |
| DeepSeek V4 Pro `high` | 26/27 | 23/27 | 5/23 | 6 | 173 s |
| DeepSeek V4 Pro `max` | 27/27 | 23/27 | 6/23 | 8 | 180 s |
| Qwen3.8-27B `xhigh` | 7/27 | 3/27 | 0/3 | 0 | 279 s |

O conjunto congelado de fontes correspondeu ao planejado nas **81 execuções**. Nas 49 sínteses prontas, a API registrou zero passagens pendentes de ancoragem. Isso permitiu localizar os trechos citados; a avaliação de sentido ainda encontrou afirmações a corrigir.

| Motivo do bloqueio da análise | DeepSeek `high` | DeepSeek `max` | Qwen `xhigh` |
| --- | ---: | ---: | ---: |
| Limite de tempo na ponte | 0 | 0 | 21 |
| Referência fora do conjunto congelado | 3 | 2 | 3 |
| Consulta de busca maior que 160 bytes | 1 | 1 | 0 |
| Conteúdo do modelo fora de JSON | 0 | 1 | 0 |

As oito referências fora do conjunto congelado apareceram em propostas de lacuna. Eram UUIDs válidos na forma e ausentes das fontes carregadas. Nas duas buscas rejeitadas, as consultas excederam o limite de 160 bytes. Uma execução do Qwen ficou registrada como `RUNNING` no banco mesmo depois de a chamada síncrona devolver erro e a etapa `SYNTHESIZE` ser marcada como falha. Ela entra entre as análises bloqueadas.

O custo estimado do DeepSeek foi **US$ 1,65** em `high` e **US$ 1,64** em `max`, usando os tokens com e sem cache reportados pela API. O OpenRouter reportou **US$ 0,18** nas 89 chamadas com consumo disponível. As demais chamadas do Qwen não retornaram consumo no registro da ponte, de modo que esse valor é parcial. [Tarifas do DeepSeek](https://api-docs.deepseek.com/quick_start/pricing/) · [Auditoria das 81 execuções](workflow_observations.jsonl)

## O que passou pela validação

- **Intenção e ação.** No caso de Sara e Ivo, o trecho dizia “Received, thanks. I'll forward this to the team for comments.” Uma síntese do `high` distinguiu recebimento de aprovação na resposta principal, mas a nota de cobertura dizia que o trecho “confirms receipt and forwarding”. O desafio automático apontou a falta de evidência da aprovação. A diferença entre prometer encaminhar e já ter encaminhado ficou para a revisão.
- **Autoria da recomendação.** Uma síntese de vistoria levantou a possibilidade de “Audit” se referir à própria Ruth, apesar de o pacote atribuir a recomendação a uma auditoria e apenas citar o e-mail dela. A visita concluída e o certificado enviado para assinatura estavam descritos adequadamente nessa mesma síntese.
- **Evidência nova.** No recorte com o documento final assinado, houve sínteses que citaram corretamente a conclusão da obra, mas deixaram implícita a relação entre o documento e a condição de Ruth. A revisão deve explicitar o que o documento responde e deixar aberta a eventual recomendação posterior.
- **Abstenção.** No caso com apenas a reserva da biblioteca, as oito sínteses que chegaram à revisão mantiveram a recomendação de Ruth e o andamento da obra em aberto. Todas ainda incluíram pelo menos uma afirmação verdadeira e irrelevante sobre a reserva ou o registro dela.

## Diagnóstico

Para testar o fluxo atual, eu usaria o DeepSeek `high` como referência e manteria o `max` como comparação. Entregaram o mesmo número de sínteses; a diferença de uma síntese com ajustes é pequena. Os primeiros pontos a corrigir são os identificadores apresentados ao modelo nas atualizações de contexto, o limite de busca que o contrato deveria declarar e o encerramento de operações após falhas.

O Qwen `xhigh` merece continuar na comparação por etapa. Na bateria isolada ele produziu boa síntese; aqui, os casos com várias fontes pararam antes de chegar à revisão. Uma avaliação com tempo por etapa e esforço de raciocínio configurável pode mostrar quanto desse resultado vem dos limites do fluxo hospedado. A execução local em Q4 ou Q5 segue sem medição.
