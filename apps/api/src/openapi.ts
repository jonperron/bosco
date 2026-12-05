import { INestApplication } from '@nestjs/common';
import { DocumentBuilder, OpenAPIObject, SwaggerModule } from '@nestjs/swagger';

/**
 * The OpenAPI document of the Nest routes, served at `/api/docs`.
 *
 * The committed contract (`apps/api/openapi.json`) is generated from the
 * Rust API; `test/openapi-nest-subset.test.ts` checks that every path and
 * schema this document holds is there, identical.
 */
export function buildOpenapiDocument(app: INestApplication): OpenAPIObject {
  const config = new DocumentBuilder()
    .setTitle('Bosco API')
    .setDescription('The socle v0 API: identity, access control, modules.')
    .setVersion('0.0')
    .setLicense('Apache-2.0', 'https://www.apache.org/licenses/LICENSE-2.0')
    .addCookieAuth('__Host-bosco_session')
    .build();

  return SwaggerModule.createDocument(app, config);
}
