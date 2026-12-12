# AWS training operations

Training launches, GPU scoring, VM starts and bucket/image uploads spend money or publish data: obtain the owner's approval for the concrete run first. Launcher dry-runs are preparation, not permission to submit. Credentials stay in environment variables or platform secret stores, never job JSON, artifacts or logs. Training-data authors must not inspect held-out gold or evaluator outputs ([training boundary](README.md)).

## Accounts and credentials

Use one region consistently (`us-east-1` in these examples). SageMaker's **ml.g5.xlarge for spot training job usage** quota must allow an instance; a new account can start at zero and a quota increase is an external operation.

Prepare a private S3 bucket, an ECR repository and an IAM role trusted by `sagemaker.amazonaws.com`. Scope the role to the chosen bucket/prefix, ECR pull, CloudWatch Logs, and `secretsmanager:GetSecretValue` for the one Hugging Face token secret. The token needs read access to the private dataset. SageMaker exposes a job's Environment, so pass the secret ARN through `--hf-secret`, never the raw token.

## Image and job preparation

From the repository root, after upload approval:

```sh
COMMIT=$(git rev-parse HEAD)
IMAGE=ACCOUNT.dkr.ecr.us-east-1.amazonaws.com/adapter-train:RUN
docker build -f experiments/adapter-train/Dockerfile --build-arg GIT_COMMIT="$COMMIT" -t "$IMAGE" .
aws ecr get-login-password --region us-east-1 | docker login --username AWS --password-stdin ACCOUNT.dkr.ecr.us-east-1.amazonaws.com
docker push "$IMAGE"
```

The image is amd64; build on x86-64 or explicitly arrange emulation. Validate a job against [config.py](adapter_train/config.py), using the actual [model pin](../../crates/assist/model.json) rather than copying a digest from documentation:

```sh
docker run --rm -v "$PWD/job.json:/job.json" "$IMAGE" check --config /job.json
```

Choose distinct S3 prefixes for data, checkpoints and output. Changing a job's config while reusing checkpoints is not a resume of the same experiment.

## Dry run and submit

From `experiments/adapter-train`:

```sh
python -m launchers.sagemaker --config s3://BUCKET/RUN/job.json --image "$IMAGE" --role ROLE_ARN --hf-secret HF_SECRET_ARN --suffix 1
```

Review the printed request, estimated spend and destination. Only after approval, run the same command with `--submit`; every regional submission needs a unique suffix. AWS credentials also need `sagemaker:CreateTrainingJob` and `iam:PassRole` for that role.

```sh
aws sagemaker describe-training-job --region us-east-1 --training-job-name adapter-train-1 --query '{status:TrainingJobStatus,secondary:SecondaryStatus,spot:BillableTimeInSeconds,run:TrainingTimeInSeconds}'
aws logs tail /aws/sagemaker/TrainingJobs --region us-east-1 --log-stream-name-prefix adapter-train-1 --follow
```

If Spot interruption exhausts the job's wait window, obtain approval to resubmit the unchanged job with a new suffix and the same checkpoint prefix. SageMaker's external restart behavior is not established by the trainer's CPU resume tests.

## Retrieval and parity

After approved access, retrieve outputs and the exact job file:

```sh
mkdir -p out
aws s3 sync s3://BUCKET/RUN/outputs/ out/
aws s3 cp s3://BUCKET/RUN/job.json out/job.json
docker run --rm -v "$PWD/out:/out" --entrypoint python "$IMAGE" -m adapter_train.export /out/adapter --job /out/job.json --out /out/centraid-adapter.gguf
```

Use [parity.py](adapter_train/parity.py)'s `prompts`, `trainer`, `engine`, and `compare` commands against the same pinned base/GGUF and untouched independent evaluation inputs. A CPU test of tensor arithmetic does not establish CUDA correctness, real GGUF mapping, a cloud SDK call, Spot recovery on S3 or on-phone logits. Collect those results for the actual run; do not inherit a previous run's verification claim.
